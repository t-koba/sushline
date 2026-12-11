#!/usr/bin/env python3
"""Measure callback-time mark-directories binding against pinned Readline 8.3-p6.

The probe reports whether the shared library exports
``rl_completion_mark_directories`` and uses public ``rl_variable_bind`` from a
completion callback to oppose the user's inputrc value. It asserts one callback,
insertion spelling, and listing-marker polarity for real-directory and
symlink-to-directory candidates under both callback override polarities. The
symlink cases also vary ``mark-symlinked-directories`` while keeping
``visible-stats`` off so it adds no independent slash.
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


def measure_once(label, argv, cwd, env, keys):
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.set_blocking(master, False)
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
    library_line, _, rest = rest.partition(b"\n")
    symbol_line, _, body = rest.partition(b"\n")
    require(version == b"readline_release=8.3", "Unexpected GNU Readline runtime version")
    key, _, loaded = library_line.partition(b"=")
    require(
        key == b"readline_library" and loaded and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )
    key, _, symbol_status = symbol_line.partition(b"=")
    require(
        key == b"mark_directories_symbol" and symbol_status in (b"available", b"unavailable"),
        f"Unexpected symbol-availability diagnostic: {symbol_line!r}",
    )
    print(f"GNU Readline diagnostic: {symbol_line.decode('ascii')}")
    return body


def assert_accepted(label, stdout, want):
    marker = b"READLINE_ACCEPTED:"
    _, separator, accepted = stdout.partition(marker)
    require(separator and accepted == want, f"{label}: unexpected accepted line {accepted!r} (want {want!r})")


def listing_slash(body):
    """Return the single real-dir listing suffix, or None for a wrong listing."""
    if body.count(b"real-dir") != 1 or b"link-dir" in body:
        return None
    if b"real-dir/\n" in body or b"real-dir/\r\n" in body:
        return "/"
    if b"real-dir\n" in body or b"real-dir\r\n" in body:
        return ""
    return None


def callback_count(result, label):
    lines = [line for line in result.stderr.splitlines() if line.startswith(b"mark_directories_callback_calls=")]
    require(len(lines) == 1, f"{label}: missing callback-count diagnostic {lines!r}")
    try:
        return int(lines[0].partition(b"=")[2])
    except ValueError:
        raise SystemExit(f"{label}: invalid callback-count diagnostic {lines[0]!r}") from None


def link_insertion_suffix(stdout, label):
    marker = b"READLINE_ACCEPTED:"
    _, separator, accepted = stdout.partition(marker)
    prefix = b"probe ./link-dir"
    require(separator and accepted.startswith(prefix),
            f"{label}: unexpected accepted line {accepted!r}")
    suffix = accepted[len(prefix):]
    require(suffix in (b"/\n", b" \n", b"\n"),
            f"{label}: unsupported symlink insertion suffix {suffix!r}")
    return suffix


def assert_listing(label, stdout, want_slash):
    marker = b"READLINE_ACCEPTED:"
    body, separator, accepted = stdout.partition(marker)
    require(
        separator and accepted == b"probe ./real-\n",
        f"{label}: unexpected accepted line {accepted!r} (want unchanged ./real-)",
    )
    slash = listing_slash(body)
    require(
        slash is not None,
        f"{label}: unexpected listing body {body!r} (want single real-dir with optional slash)",
    )
    require(slash == want_slash, f"{label}: listing slash {slash!r} (want {want_slash!r})")
    return accepted, body, slash


def link_listing_slash(body):
    """Return the single link-dir listing suffix, or None for a wrong listing."""
    if body.count(b"link-dir") != 1 or b"real-dir" in body:
        return None
    if b"link-dir/\n" in body or b"link-dir/\r\n" in body:
        return "/"
    if b"link-dir\n" in body or b"link-dir\r\n" in body:
        return ""
    return None


def assert_link_listing(label, stdout, want_slash):
    marker = b"READLINE_ACCEPTED:"
    body, separator, accepted = stdout.partition(marker)
    require(
        separator and accepted == b"probe ./link-\n",
        f"{label}: unexpected accepted line {accepted!r} (want unchanged ./link-)",
    )
    slash = link_listing_slash(body)
    require(
        slash is not None,
        f"{label}: unexpected listing body {body!r} (want single link-dir with optional slash)",
    )
    require(slash == want_slash, f"{label}: listing slash {slash!r} (want {want_slash!r})")
    return accepted, body, slash


def self_test():
    # Marked insertion appends a slash with no added space; an unmarked
    # real directory inserts the bare spelling (a directory, so no space).
    for gnu_suffix in (b"/\n", b"\n"):
        want = b"probe ./real-dir" + gnu_suffix
        output = b"readline_release=8.3\nreadline_library=/pinned\nmark_directories_symbol=unavailable\nREADLINE_ACCEPTED:" + want
        body = gnu_body(output, Path("/pinned"))
        assert_accepted("self-test", body, want)
    for bad in (b"probe ./real-dir \n", b"probe ./real-dir//\n", b"probe ./link-dir/\n"):
        try:
            assert_accepted("self-test", b"READLINE_ACCEPTED:" + bad, b"probe ./real-dir/\n")
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Accepted-line validator accepted {bad!r}")
    for suffix, slash in ((b"", ""), (b"/", "/")):
        output = b"probe> \n" + b"real-dir" + suffix + b"\nREADLINE_ACCEPTED:probe ./real-\n"
        _, _, got = assert_listing("self-test", output, slash)
        require(got == slash, "listing validator misclassified")
    for suffix, wrong_slash in ((b"", "/"), (b"/", "")):
        output = b"probe> \nreal-dir" + suffix + b"\nREADLINE_ACCEPTED:probe ./real-\n"
        try:
            assert_listing("self-test wrong polarity", output, wrong_slash)
        except SystemExit:
            pass
        else:
            raise SystemExit("Listing validator accepted the opposite slash polarity")
    for bad in (
        b"probe> \nreal-dir \nREADLINE_ACCEPTED:probe ./real-\n",
        b"probe> \nreal-dir\nREADLINE_ACCEPTED:probe ./real-dir\n",
        b"probe> \nreal-dir\nreal-dir\nREADLINE_ACCEPTED:probe ./real-\n",
        b"probe> \nlink-dir\nREADLINE_ACCEPTED:probe ./real-\n",
    ):
        try:
            assert_listing("self-test", bad, "")
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Listing validator accepted {bad!r}")
    for suffix in (b"/\n", b" \n", b"\n"):
        output = b"READLINE_ACCEPTED:probe ./link-dir" + suffix
        require(link_insertion_suffix(output, "self-test") == suffix,
                "symlink insertion validator misclassified")
    for bad in (b"probe ./other-dir/\n", b"probe ./link-dir//\n", b"probe ./link-dirx\n"):
        try:
            link_insertion_suffix(b"READLINE_ACCEPTED:" + bad, "self-test")
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Symlink insertion validator accepted {bad!r}")
    for suffix, slash in ((b"", ""), (b"/", "/")):
        output = b"probe> \n" + b"link-dir" + suffix + b"\nREADLINE_ACCEPTED:probe ./link-\n"
        _, _, got = assert_link_listing("self-test", output, slash)
        require(got == slash, "link listing validator misclassified")
    for suffix, wrong_slash in ((b"", "/"), (b"/", "")):
        output = b"probe> \nlink-dir" + suffix + b"\nREADLINE_ACCEPTED:probe ./link-\n"
        try:
            assert_link_listing("self-test wrong polarity", output, wrong_slash)
        except SystemExit:
            pass
        else:
            raise SystemExit("Link listing validator accepted the opposite slash polarity")
    for bad in (
        b"probe> \nlink-dir \nREADLINE_ACCEPTED:probe ./link-\n",
        b"probe> \nlink-dir\nREADLINE_ACCEPTED:probe ./link-dir\n",
        b"probe> \nlink-dir\nlink-dir\nREADLINE_ACCEPTED:probe ./link-\n",
        b"probe> \nreal-dir\nREADLINE_ACCEPTED:probe ./link-\n",
        b"probe> \nlink-dir\nREADLINE_ACCEPTED:probe ./real-\n",
    ):
        try:
            assert_link_listing("self-test", bad, "")
        except SystemExit:
            pass
        else:
            raise SystemExit(f"Link listing validator accepted {bad!r}")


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
        (cwd / "link-dir").symlink_to("real-dir", target_is_directory=True)
        inputrc = root / "inputrc"
        env = {"LC_ALL": "C", "TERM": "dumb", "INPUTRC": str(inputrc)}
        for inputrc_value, override_flag, want in (
            ("off", "--override-on", b"probe ./real-dir/\n"),
            ("on", "--override-off", b"probe ./real-dir\n"),
        ):
            # Insertion: TAB completes the single real-directory match.
            inputrc.write_text(
                "set editing-mode emacs\nset enable-bracketed-paste off\n"
                f"set mark-directories {inputrc_value}\n",
                encoding="ascii",
            )
            label = f"GNU Readline insertion (inputrc {inputrc_value}, rl_variable_bind {override_flag})"
            result = measure_once(
                label, [probe, override_flag], cwd, env, b"probe ./real-" + b"\t" + b"\r",
            )
            body = gnu_body(result.stdout, expected_library)
            assert_accepted(label, body, want)
            require(callback_count(result, label) == 1, f"{label}: expected exactly one completion callback")
            # Bounded listing: bind Ctrl-O to possible-completions and assert
            # the single-row marker follows the callback override.
            inputrc.write_text(
                "set editing-mode emacs\nset enable-bracketed-paste off\n"
                f"set mark-directories {inputrc_value}\n"
                '"\\C-i": complete\n"\\C-o": possible-completions\n',
                encoding="ascii",
            )
            listing_label = f"GNU Readline listing (inputrc {inputrc_value}, rl_variable_bind {override_flag})"
            listing = measure_once(
                listing_label, [probe, override_flag], cwd, env, b"probe ./real-" + b"\x0f" + b"\r",
            )
            listing_body = gnu_body(listing.stdout, expected_library)
            calls = callback_count(listing, listing_label)
            require(calls == 1, f"{listing_label}: expected exactly one completion callback, got {calls}")
            want_slash = "/" if override_flag == "--override-on" else ""
            _, listing_bytes, slash = assert_listing(listing_label, listing_body, want_slash)
            print(f"{listing_label}: callback_calls={calls} listing_slash={slash!r} listing_body={listing_bytes!r}")
        # Bounded symlink listing: the callback still only opposes
        # mark-directories, while mark-symlinked-directories varies via inputrc
        # only and visible-stats stays off so it adds no independent slash.
        for inputrc_mark, override_flag in (("off", "--override-on"), ("on", "--override-off")):
            for symlink_value in ("off", "on"):
                inputrc.write_text(
                    "set editing-mode emacs\nset enable-bracketed-paste off\n"
                    f"set mark-directories {inputrc_mark}\n"
                    f"set mark-symlinked-directories {symlink_value}\n"
                    "set visible-stats off\n"
                    '"\\C-i": complete\n"\\C-o": possible-completions\n',
                    encoding="ascii",
                )
                insertion_label = (
                    f"GNU Readline link insertion (mark-directories inputrc {inputrc_mark}, "
                    f"rl_variable_bind {override_flag}, "
                    f"mark-symlinked-directories inputrc {symlink_value})"
                )
                link_insertion = measure_once(
                    insertion_label, [probe, override_flag], cwd, env,
                    b"probe ./link-" + b"\t" + b"\r",
                )
                insertion_body = gnu_body(link_insertion.stdout, expected_library)
                insertion_calls = callback_count(link_insertion, insertion_label)
                require(
                    insertion_calls == 1,
                    f"{insertion_label}: expected exactly one completion callback, got {insertion_calls}",
                )
                insertion_suffix = link_insertion_suffix(insertion_body, insertion_label)
                print(
                    f"{insertion_label}: callback_calls={insertion_calls} "
                    f"accepted_suffix={insertion_suffix!r}"
                )
                link_label = (
                    f"GNU Readline link listing (mark-directories inputrc {inputrc_mark}, "
                    f"rl_variable_bind {override_flag}, "
                    f"mark-symlinked-directories inputrc {symlink_value})"
                )
                link_listing = measure_once(
                    link_label, [probe, override_flag], cwd, env, b"probe ./link-" + b"\x0f" + b"\r",
                )
                link_body = gnu_body(link_listing.stdout, expected_library)
                link_calls = callback_count(link_listing, link_label)
                require(link_calls == 1, f"{link_label}: expected exactly one completion callback, got {link_calls}")
                want_link_slash = "/" if override_flag == "--override-on" else ""
                link_accepted, link_bytes, link_slash = assert_link_listing(
                    link_label, link_body, want_link_slash,
                )
                print(
                    f"{link_label}: callback_calls={link_calls} "
                    f"listing_slash={link_slash!r} accepted={link_accepted!r} "
                    f"listing_body={link_bytes!r}"
                )
        print("Readline 8.3-p6: bounded insertion and listing measurements completed")


def main():
    self_test()
    if "--self-test" in sys.argv:
        return
    run()


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f"GNU Readline mark-directories probe: {error}") from None
