#!/usr/bin/env python3
"""Measure default classification of an entry-rewritten filename alias."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tty


# Raw bytes are preserved: the hook also sees these non-matching entries.
EXPECTED_ENTRY_CALLS = sorted(
    [
        b"rewrite_entry=. length=1",
        b"rewrite_entry=.. length=2",
        b"rewrite_entry=raw-\xff length=5",
        b"rewrite_entry=other length=5",
        b"rewrite_entry=real-dir length=8",
    ]
)


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure_once(label, argv, cwd, env, key):
    master, slave = os.openpty()
    try:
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
    return result


def measure_stable(label, argv, cwd, env, key):
    """Run twice and require byte-identical results (stable-repetition guard)."""
    first = measure_once(label + " (run 1)", argv, cwd, env, key)
    second = measure_once(label + " (run 2)", argv, cwd, env, key)
    require(first.stdout == second.stdout, f"{label}: unstable stdout across repetitions")
    require(
        sorted(first.stderr.splitlines()) == sorted(second.stderr.splitlines()),
        f"{label}: unstable stderr across repetitions",
    )
    return first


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


def assert_entry_log(label, stderr):
    calls = sorted(stderr.splitlines())
    require(calls == EXPECTED_ENTRY_CALLS, f"{label}: unexpected entry hook calls {calls!r}")


def insertion_slash(accepted):
    """Return the insertion suffix classification, or None for a wrong spelling."""
    if accepted == b"probe ./alias-dir/\n":
        return "/"
    if accepted == b"probe ./alias-dir \n":
        return " "
    return None


def assert_insertion(label, stdout, *, gnu):
    marker = b"READLINE_ACCEPTED:" if gnu else b"SUSHLINE_ACCEPTED:"
    _, separator, accepted = stdout.partition(marker)
    slash = insertion_slash(accepted)
    require(
        separator and slash is not None,
        f"{label}: unexpected accepted line {accepted!r} (want ./alias-dir with slash or space)",
    )
    return accepted, slash


def export_visible_marker(records):
    """Return the export candidate suffix classification, or None for a wrong block."""
    if records == b"1\n./ali\n6:11\n./alias-dir/\n":
        return "/"
    if records == b"1\n./ali\n6:11\n./alias-dir\n":
        return ""
    return None


def assert_export(label, stdout, *, gnu):
    marker = b"READLINE_ACCEPTED:" if gnu else b"SUSHLINE_ACCEPTED:"
    body, separator, accepted = stdout.partition(marker)
    require(separator and accepted == b"probe ./ali\n", f"{label}: unexpected accepted line {accepted!r}")
    prompt, eol, records = body.partition(b"\r\n")
    require(eol and b"\n" not in prompt, f"{label}: missing prompt terminator before export")
    if not gnu:
        records, redraw, display = records.partition(b"\x1b[1G")
        require(
            redraw and display.endswith(b"\r\n") and b"\n" not in display[:-2],
            f"{label}: missing single-line redraw after export",
        )
    visible_marker = export_visible_marker(records)
    require(
        visible_marker is not None,
        f"{label}: unexpected complete export block {records!r} (want single ./alias-dir candidate with optional slash)",
    )
    slash = "/" if records.endswith(b"/\n") else ""
    return accepted, records, slash, visible_marker


def listing_slash(body):
    """Return the single alias-dir listing suffix, or None for a wrong listing."""
    # The listing is bounded to one candidate; other names must not appear.
    if body.count(b"alias-dir") != 1 or b"real-dir" in body or b"other" in body:
        return None
    if b"alias-dir/\n" in body or b"alias-dir/\r\n" in body:
        return "/"
    if b"alias-dir\n" in body or b"alias-dir\r\n" in body:
        return ""
    return None


def assert_listing(label, stdout, *, gnu):
    marker = b"READLINE_ACCEPTED:" if gnu else b"SUSHLINE_ACCEPTED:"
    body, separator, accepted = stdout.partition(marker)
    require(
        separator and accepted == b"probe ./ali\n",
        f"{label}: unexpected accepted line {accepted!r} (want unchanged ./ali)",
    )
    slash = listing_slash(body)
    require(
        slash is not None,
        f"{label}: unexpected listing body {body!r} (want single alias-dir with optional slash)",
    )
    return accepted, body, slash


def report_kind(kind, gnu_accepted, gnu_slash, sush_accepted, sush_slash, gnu_records=None, sush_records=None, gnu_visible=None, sush_visible=None):
    """Report measured classifications without failing on implementation drift."""
    comparison_match = (gnu_slash == sush_slash and gnu_visible == sush_visible)
    print(f"{kind}: gnu_accepted={gnu_accepted!r} sushline_accepted={sush_accepted!r}")
    if gnu_records is not None or sush_records is not None:
        print(f"{kind}: gnu_records={gnu_records!r} sushline_records={sush_records!r}")
    print(f"{kind}: gnu_slash={gnu_slash!r} sushline_slash={sush_slash!r}")
    print(f"{kind}: gnu_visible_marker={gnu_visible!r} sushline_visible_marker={sush_visible!r}")
    print(f"{kind}: comparison_match={comparison_match!r}")
    return comparison_match


def self_test():
    for gnu, marker in ((True, b"READLINE_ACCEPTED:"), (False, b"SUSHLINE_ACCEPTED:")):
        for accepted, slash in ((b"probe ./alias-dir \n", " "), (b"probe ./alias-dir/\n", "/")):
            output = b"probe> " + marker + accepted
            got_accepted, got_slash = assert_insertion("self-test", output, gnu=gnu)
            require(got_accepted == accepted and got_slash == slash, "insertion validator misclassified")
        for bad in (
            b"probe ./alias-dir\n",
            b"probe ./real-dir \n",
            b"probe ./real-dir/\n",
            b"probe ./alias-dir  \n",
            b"probe ./alias-dir//\n",
            b"probe ./other \n",
        ):
            try:
                assert_insertion("self-test", b"probe> " + marker + bad, gnu=gnu)
            except SystemExit:
                pass
            else:
                raise SystemExit(f"Insertion validator accepted {bad!r}")
    for gnu, marker, redraw in (
        (True, b"READLINE_ACCEPTED:", b""),
        (False, b"SUSHLINE_ACCEPTED:", b"\x1b[1Gprobe> probe ./ali\x1b[K\r\n"),
    ):
        for suffix in (b"", b"/"):
            records = b"1\n./ali\n6:11\n./alias-dir" + suffix + b"\n"
            output = b"probe> \r\n" + records + redraw + marker + b"probe ./ali\n"
            _, got_records, slash, visible = assert_export("self-test", output, gnu=gnu)
            require(got_records == records, "export validator misread records")
            require(slash == ("/" if suffix else ""), "export slash misclassified")
            require(visible == ("/" if suffix else ""), "export visible marker misclassified")
        for bad_records in (
            b"1\n./ali\n6:11\n./alias-dir \n",
            b"1\n./ali\n6:11\n./real-dir\n",
            b"1\n./ali\n6:11\n./real-dir/\n",
            b"1\n./ali\n6:11\n./alias-dir//\n",
            b"2\n./ali\n6:11\n./alias-dir\n./alias-dir\n",
            b"1\n./ali\n6:11\n",
        ):
            output = b"probe> \r\n" + bad_records + redraw + marker + b"probe ./ali\n"
            try:
                assert_export("self-test", output, gnu=gnu)
            except SystemExit:
                pass
            else:
                raise SystemExit(f"Export validator accepted {bad_records!r}")
        try:
            assert_export("self-test", b"probe> \r\n" + b"1\n./ali\n6:11\n./alias-dir\n" + redraw + marker + b"probe ./alias-dir \n", gnu=gnu)
        except SystemExit:
            pass
        else:
            raise SystemExit("Export validator accepted an inserted accepted line")
    require(
        report_kind("self-test insertion", b"probe ./alias-dir \n", " ", b"probe ./alias-dir/\n", "/", gnu_visible="", sush_visible="") is False,
        "reporting should show comparison_match=False on drift",
    )
    require(
        report_kind("self-test insertion", b"probe ./alias-dir/\n", "/", b"probe ./alias-dir/\n", "/", gnu_visible="", sush_visible="") is True,
        "reporting should show comparison_match=True when classifications agree",
    )
    require(
        report_kind("self-test export", b"probe ./ali\n", "", b"probe ./ali\n", "/", gnu_records=b"1\n./ali\n6:11\n./alias-dir\n", sush_records=b"1\n./ali\n6:11\n./alias-dir/\n", gnu_visible="", sush_visible="/") is False,
        "export reporting should show comparison_match=False on drift",
    )
    for gnu, marker in ((True, b"READLINE_ACCEPTED:"), (False, b"SUSHLINE_ACCEPTED:")):
        for suffix, slash in ((b"", ""), (b"/", "/")):
            output = b"probe> \n" + b"alias-dir" + suffix + b"\n" + marker + b"probe ./ali\n"
            _, _, got = assert_listing("self-test", output, gnu=gnu)
            require(got == slash, "listing validator misclassified")
        for bad in (
            b"probe> \nalias-dir \n" + marker + b"probe ./ali\n",
            b"probe> \nreal-dir\n" + marker + b"probe ./ali\n",
            b"probe> \nalias-dir\nalias-dir\n" + marker + b"probe ./ali\n",
            b"probe> \nalias-dir/\n" + marker + b"probe ./alias-dir \n",
        ):
            try:
                assert_listing("self-test", bad, gnu=gnu)
            except SystemExit:
                pass
            else:
                raise SystemExit(f"Listing validator accepted {bad!r}")
    assert_entry_log("self-test", b"\n".join(EXPECTED_ENTRY_CALLS))
    try:
        assert_entry_log("self-test", b"rewrite_entry=real-dir length=8")
    except SystemExit:
        pass
    else:
        raise SystemExit("Entry-log validator accepted a truncated log")


def run(harness):
    require(os.environ.get("READLINE_ORACLE_VERSION") == "8.3", "Readline 8.3 is required")
    require(os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6", "Readline patch level 6 is required")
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
        (cwd / "real-dir").mkdir()
        (cwd / "other").touch()
        raw = os.fsencode(str(cwd)) + b"/raw-\xff"
        fd = os.open(raw, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
        os.close(fd)
        require(not (cwd / "alias-dir").exists(), "alias-dir must remain a rewrite alias")
        inputrc = root / "inputrc"
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc), "SUSHLINE_PROMPT": "probe> "}
        for mode in ("insertion", "export", "listing"):
            if mode == "insertion":
                mark, stats, binding, key = "on", "off", '"\\C-o": export-completions\n', b"\t"
            elif mode == "export":
                mark, stats, binding, key = "off", "on", '"\\C-o": export-completions\n', b"\x0f"
            else:
                # Bounded listing: reuse the existing control key for
                # possible-completions so the single alias-dir row is listed.
                mark, stats, binding, key = "on", "off", '"\\C-o": possible-completions\n', b"\x0f"
            inputrc.write_text(
                f"set enable-bracketed-paste off\nset mark-directories {mark}\nset visible-stats {stats}\n"
                f'"\\C-i": complete\n{binding}',
                encoding="ascii",
            )
            kind = mode
            gnu_result = measure_stable(f"GNU Readline ({kind})", [probe], cwd, env, key)
            assert_entry_log(f"GNU Readline ({kind})", gnu_result.stderr)
            gnu_body_bytes = gnu_body(gnu_result.stdout, expected_library)
            sush_env = {
                **env,
                "SUSHLINE_FILENAME_ENTRY_FROM": "real-dir",
                "SUSHLINE_FILENAME_ENTRY_TO": "alias-dir",
            }
            require(
                "SUSHLINE_FILENAME_COMPLETIONS" not in sush_env,
                "Sushline must use the entry hook, not canned completions",
            )
            sushline = measure_stable(f"Sushline ({kind})", [harness], cwd, sush_env, key)
            require(not sushline.stderr, f"Sushline ({kind}): unexpected stderr {sushline.stderr!r}")
            if mode == "export":
                gnu_accepted, gnu_records, gnu_slash, gnu_visible = assert_export(
                    f"GNU Readline ({kind})", gnu_body_bytes, gnu=True,
                )
                sush_accepted, sush_records, sush_slash, sush_visible = assert_export(
                    f"Sushline ({kind})", sushline.stdout, gnu=False,
                )
                report_kind(
                    f"Sushline vs GNU ({kind})", gnu_accepted, gnu_slash, sush_accepted, sush_slash,
                    gnu_records=gnu_records, sush_records=sush_records,
                    gnu_visible=gnu_visible, sush_visible=sush_visible,
                )
                require(gnu_slash == "" and gnu_visible == "", f"GNU Readline ({kind}): pinned 8.3-p6 baseline must list the alias without a slash")
                require(
                    sush_slash == gnu_slash and sush_visible == gnu_visible,
                    f"Sushline ({kind}): parity with the pinned GNU baseline is required",
                )
            elif mode == "insertion":
                gnu_accepted, gnu_slash = assert_insertion(
                    f"GNU Readline ({kind})", gnu_body_bytes, gnu=True,
                )
                sush_accepted, sush_slash = assert_insertion(
                    f"Sushline ({kind})", sushline.stdout, gnu=False,
                )
                report_kind(
                    f"Sushline vs GNU ({kind})", gnu_accepted, gnu_slash, sush_accepted, sush_slash,
                    gnu_visible="", sush_visible="",
                )
                require(gnu_slash == " ", f"GNU Readline ({kind}): pinned 8.3-p6 baseline must insert the alias with a space")
                require(
                    sush_slash == gnu_slash,
                    f"Sushline ({kind}): parity with the pinned GNU baseline is required",
                )
            else:
                gnu_accepted, gnu_body_listing, gnu_slash = assert_listing(
                    f"GNU Readline ({kind})", gnu_body_bytes, gnu=True,
                )
                sush_accepted, sush_body_listing, sush_slash = assert_listing(
                    f"Sushline ({kind})", sushline.stdout, gnu=False,
                )
                report_kind(
                    f"Sushline vs GNU ({kind})", gnu_accepted, gnu_slash, sush_accepted, sush_slash,
                    gnu_visible="", sush_visible="",
                )
                print(f"{kind}: gnu_listing={gnu_body_listing!r} sushline_listing={sush_body_listing!r}")
                require(gnu_slash == "", f"GNU Readline ({kind}): pinned 8.3-p6 baseline must list the alias without a slash")
                require(
                    sush_slash == gnu_slash,
                    f"Sushline ({kind}): parity with the pinned GNU baseline is required",
                )


if __name__ == "__main__":
    require(len(sys.argv) == 2, f"Usage: {sys.argv[0]} HARNESS | --self-test")
    self_test()
    if sys.argv[1] != "--self-test":
        run(Path(sys.argv[1]).resolve())
