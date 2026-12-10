#!/usr/bin/env python3
"""Measure per-attempt rl_completion_mark_symlink_dirs override against pinned Readline 8.3-p6.

The completion callback sets ``rl_completion_mark_symlink_dirs`` opposite the
user's ``mark-symlinked-directories`` inputrc value for one attempt, with
``mark-directories`` on. The driver requires insertion to follow the callback
value rather than the inputrc value in both polarities.
"""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tty


READLINE_SOURCE_SHA256 = "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"
READLINE_CONFIGURE_FLAGS = "--with-shared-termcap-library"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def measure_once(label, argv, cwd, env, key):
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.set_blocking(master, False)
        keys = b"probe ./lin" + key + b"\r"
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


def assert_accepted(label, stdout, want):
    marker = b"READLINE_ACCEPTED:"
    _, separator, accepted = stdout.partition(marker)
    require(separator and accepted == want, f"{label}: unexpected accepted line {accepted!r} (want {want!r})")


def self_test():
    # A marked symlink directory inserts a trailing slash with no added space;
    # an unmarked one inserts the bare spelling (still a directory, so no space).
    for gnu_suffix in (b"/\n", b"\n"):
        want = b"probe ./link-dir" + gnu_suffix
        output = b"readline_release=8.3\nreadline_library=/pinned\nREADLINE_ACCEPTED:" + want
        body = gnu_body(output, Path("/pinned"))
        assert_accepted("self-test", body, want)
    for bad in (b"probe ./link-dir \n", b"probe ./real-dir/\n", b"probe ./link-dir  \n"):
        try:
            assert_accepted("self-test", b"READLINE_ACCEPTED:" + bad, b"probe ./link-dir/\n")
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Accepted-line validator accepted {bad!r}")


def run():
    require(os.environ.get("READLINE_ORACLE_VERSION") == "8.3", "Readline 8.3 is required")
    require(os.environ.get("READLINE_ORACLE_PATCHLEVEL") == "6", "Readline patch level 6 is required")
    require(
        os.environ.get("READLINE_ORACLE_SHA256") == READLINE_SOURCE_SHA256,
        "Requires the pinned Readline 8.3-p6 source and exact SHA-256",
    )
    require(
        os.environ.get("READLINE_ORACLE_CONFIGURE_FLAGS") == READLINE_CONFIGURE_FLAGS,
        "Requires the pinned --with-shared-termcap-library configuration",
    )
    prefix = Path.home() / ".cache/sushline/readline-oracle"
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
    expected_library = library.resolve()
    require(expected_library.parent == library.parent.resolve(), "Unexpected Readline library location")

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        probe = root / "probe"
        env = {"PATH": os.defpath, "LC_ALL": "C", "TERM": "dumb"}
        subprocess.run(
            [
                "cc", "-std=c11", "-fPIC", "-Wall", "-Wextra", "-Werror", f"-I{include}",
                f"-Wl,-rpath,{library.parent}", Path(__file__).with_suffix(".c"), library,
                "-ldl", "-o", probe,
            ],
            check=True, timeout=10, env=env,
        )
        cwd = root / "cwd"
        cwd.mkdir()
        (cwd / "real-dir").mkdir()
        link = cwd / "link-dir"
        # link-dir must be a symlink to a directory for the mark test.
        link.symlink_to("real-dir", target_is_directory=True)
        inputrc = root / "inputrc"
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc)}
        for inputrc_value, override_flag, want in (
            ("off", "--override-on", b"probe ./link-dir/\n"),
            ("on", "--override-off", b"probe ./link-dir\n"),
        ):
            inputrc.write_text(
                "set editing-mode emacs\nset enable-bracketed-paste off\n"
                f"set mark-directories on\nset mark-symlinked-directories {inputrc_value}\n",
                encoding="ascii",
            )
            label = f"GNU Readline (inputrc {inputrc_value}, callback {override_flag})"
            result = measure_once(label, [probe, override_flag], cwd, env, b"\t")
            body = gnu_body(result.stdout, expected_library)
            assert_accepted(label, body, want)
        print("Readline 8.3-p6: callback rl_completion_mark_symlink_dirs overrides inputrc for one attempt")


def main():
    self_test()
    if "--self-test" in sys.argv:
        return
    run()


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"GNU Readline mark-symlink-dirs probe: {error}") from None
