#!/usr/bin/env python3
"""Measure GNU/Sushline completion exports and colored listings."""

from itertools import permutations
import os
from pathlib import Path
import re
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import tty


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


def gnu_output(stdout, expected_library):
    version, _, rest = stdout.partition(b"\n")
    library_line, _, stdout = rest.partition(b"\n")
    require(version == b"readline_release=8.3", "Unexpected GNU Readline runtime version")
    key, _, loaded = library_line.partition(b"=")
    require(
        key == b"readline_library" and loaded and Path(os.fsdecode(loaded)).resolve() == expected_library,
        "The probe did not load the pinned GNU Readline library",
    )
    output, _, accepted = stdout.partition(b"READLINE_ACCEPTED:")
    require(accepted == b"probe ./mat\n", "Unexpected GNU Readline accepted line")
    return output


def gnu_records(stdout, expected_library):
    return gnu_output(stdout, expected_library).partition(b"\r\n")[2]


def require_filename_style(listing, name, style, label):
    if style is None:
        sgr_prefix = rb"\x1b\[(?:target|[0-?]*)m" + re.escape(name.encode())
        require(
            not re.search(sgr_prefix, listing),
            f"{label}: {name} unexpectedly had an SGR prefix",
        )
        require(
            name.encode() + b"\x1b[0m" in listing,
            f"{label}: {name} did not retain the measured trailing reset",
        )
        return
    sequence = f"\x1b[{style}m{name}\x1b[0m".encode()
    require(sequence in listing, f"{label}: {name} did not use measured style {style!r}")


def filename_sgr_style(output, name):
    for spelling in (name.encode(), b"./" + name.encode()):
        match = re.search(rb"\x1b\[(target|[0-?]*)m" + re.escape(spelling), output)
        if match is not None:
            return match.group(1).decode("ascii")
    return None


def filename_marker_follows_reset(output, name, marker):
    name_bytes = name.encode()
    name_start = output.find(name_bytes)
    if name_start < 0:
        return False
    reset_start = output.find(b"\x1b[0m", name_start + len(name_bytes))
    if reset_start < 0:
        return False
    row_end = output.find(b"\n", reset_start)
    if row_end < 0:
        row_end = len(output)
    following = re.sub(
        rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", output[reset_start + 4:row_end]
    )
    return following.lstrip(b" \t").startswith(marker.encode())


def require_link_target_style(output, name, style, label):
    observed = filename_sgr_style(output, name)
    require(
        observed == style,
        f"{label}: target SGR {observed!r} did not match {style!r}",
    )
    spellings = (name.encode(), b"./" + name.encode())
    if style is None:
        require(
            any(spelling + b"@" in output for spelling in spellings),
            f"{label}: unstyled link marker left the label",
        )
    else:
        sequences = (
            f"\x1b[{style}m".encode() + spelling + b"\x1b[0m"
            for spelling in spellings
        )
        require(
            any(sequence in output for sequence in sequences),
            f"{label}: {name} did not use measured style {style!r} before its marker",
        )


def check_gnu_colored_listing(
    output, names, marker, label, colors, expected_styles=None, expected_unstyled=(),
    expected_unmarked=(),
):
    prompt = output.rfind(b"probe> ")
    require(prompt >= 0, f"{label}: missing GNU prompt before listing")
    listing_start = prompt + len(b"probe> ")
    line_break = next(
        (
            ending
            for ending in (b"\r\n", b"\n")
            if output.startswith(ending, listing_start)
        ),
        None,
    )
    require(line_break, f"{label}: missing line break before listing")
    listing = output[listing_start + len(line_break):]
    print(f"{label}: LS_COLORS={colors!r} listing={listing!r}")
    # Ignore CSI parameters, including colons, when checking the visible listing.
    # Match literal `targetm` first so CSI doesn't consume just its initial `t`.
    visible = re.sub(rb"\x1b\[(?:targetm|[0-?]*[ -/]*[@-~])", b"", listing).split()
    # Filename display can use basenames; compare a returned ./ prefix as written.
    expected = sorted(
        [f"{name}{marker}".encode() for name in names]
        + [name.encode() for name in expected_unmarked]
    )
    require(
        sorted(visible) in (expected, [b"./" + name for name in expected]),
        f"{label}: unexpected listing candidates {visible!r}",
    )
    for name, style in (expected_styles or {}).items():
        require_filename_style(listing, name, style, label)
    for name in expected_unstyled:
        require_filename_style(listing, name, None, label)


def check_sushline_colored_listing(
    stdout, names, marker, label, expected_styles=None, expected_unstyled=(),
    expected_unmarked=(),
):
    body, accepted_marker, accepted = stdout.partition(b"SUSHLINE_ACCEPTED:")
    require(
        accepted_marker and accepted == b"probe ./mat\n",
        f"{label}: unexpected accepted line {accepted!r}",
    )
    visible_lines = re.sub(
        rb"\x1b\[(?:targetm|[0-?]*[ -/]*[@-~])", b"", body
    ).splitlines()
    prompts = [
        index for index, line in enumerate(visible_lines) if line.startswith(b"probe> ")
    ]
    require(len(prompts) >= 2, f"{label}: missing prompt around listing")
    listing_rows = visible_lines[prompts[0] + 1:prompts[-1]]
    listed_candidates = sorted(
        token for row in listing_rows for token in row.split()
    )
    expected_candidates = sorted(
        [f"{name}{marker}".encode() for name in names]
        + [name.encode() for name in expected_unmarked]
    )
    require(
        listed_candidates
        in (expected_candidates, [b"./" + name for name in expected_candidates]),
        f"{label}: unexpected listing candidates {listed_candidates!r}",
    )
    for name, style in (expected_styles or {}).items():
        require_filename_style(body, name, style, label)
    for name in expected_unstyled:
        require_filename_style(body, name, None, label)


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
    # The CI installer verifies the patch series; the runtime reports only major/minor.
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
        block_device = root / "block-device"
        block_device.mkdir()
        block_node = block_device / "match-block"
        # Create only an inert 0:0 node; completion uses metadata and never opens it.
        # pinned Ubuntu oracle job already uses sudo for setup.
        subprocess.run(
            ["sudo", "-n", "mknod", str(block_node), "b", "0", "0"],
            check=True,
            timeout=5,
        )
        block_info = block_node.stat()
        require(
            stat.S_ISBLK(block_info.st_mode)
            and os.major(block_info.st_rdev) == 0
            and os.minor(block_info.st_rdev) == 0,
            "The temporary completion candidate is not the inert 0:0 block device",
        )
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

        single_candidate = root / "single-candidate"
        single_candidate.mkdir()
        (single_candidate / "match-file").touch()
        single_expected = b"1\n./mat\n6:11\n./match-file\n"
        for locale in ("C", "C.UTF-8"):
            label = f"single candidate; locale {locale}"
            single_env = {**env, "LC_ALL": locale}
            gnu = gnu_records(
                measure(f"GNU Readline ({label})", probe, single_candidate, single_env), expected_library
            )
            sushline = sushline_records(
                measure(f"Sushline ({label})", harness, single_candidate, single_env)
            )
            require(gnu == single_expected, f"GNU Readline ({label}): unexpected records {gnu!r}")
            require(sushline == single_expected, f"Sushline ({label}): unexpected records {sushline!r}")

        no_candidates = root / "no-candidates"
        no_candidates.mkdir()
        empty_gnu = gnu_records(
            measure("GNU Readline (no candidates)", probe, no_candidates, env),
            expected_library,
        )
        empty_sushline = sushline_records(
            measure("Sushline (no candidates)", harness, no_candidates, env)
        )
        empty_expected = b"0\n./mat\n6:11\n"
        require(empty_gnu == empty_expected, "Unexpected GNU Readline no-match records")
        require(empty_sushline == empty_expected, "Unexpected Sushline no-match records")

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

        mixed_names = root / "match-file-and-matinee"
        mixed_names.mkdir()
        for name in ("match-file", "matinee"):
            (mixed_names / name).touch()
        label = "fully typed common prefix"
        fully_typed_expected = b"3\n./mat\n6:11\n./mat\n./match-file\n./matinee\n"
        gnu = gnu_records(
            measure(f"GNU Readline ({label})", probe, mixed_names, env), expected_library
        )
        sushline = sushline_records(measure(f"Sushline ({label})", harness, mixed_names, env))
        require(
            gnu == fully_typed_expected,
            f"{label}: unexpected GNU Readline export records {gnu!r}",
        )
        require(
            sushline == fully_typed_expected,
            f"{label}: unexpected Sushline export records {sushline!r}",
        )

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

        def check_prefix_case(case, suffixes, raw_prefix, trimmed_prefix):
            prefix_case = root / case
            prefix_case.mkdir()
            basename = b"match-"
            for suffix in suffixes:
                path = os.path.join(os.fsencode(prefix_case), basename + suffix)
                fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
                os.close(fd)
            with os.scandir(os.fsencode(prefix_case)) as entries:
                order = tuple(entry.name[len(basename):] for entry in entries)
            print(f"{case}: filesystem suffix order={order!r}")
            require(sorted(order) == sorted(suffixes), f"{case}: unexpected filesystem entries")

            # These fixture suffixes end at the split scalar or its invalid substitute.
            def scalar(suffix):
                try:
                    return suffix[len(trimmed_prefix):].decode("utf-8")
                except UnicodeDecodeError:
                    return None

            scalars = [scalar(suffix) for suffix in order]
            trim = any(a is not None and b is not None and a != b for a, b in zip(scalars, scalars[1:]))
            utf8_prefix = trimmed_prefix if trim else raw_prefix
            rows = [b"./" + basename + suffix for suffix in sorted(suffixes)]
            for locale, prefix in (("C", raw_prefix), ("C.UTF-8", utf8_prefix)):
                expected = b"\n".join((
                    str(len(rows) + 1).encode(), b"./mat", b"6:11", b"./" + basename + prefix,
                    *rows, b"",
                ))
                prefix_env = {**env, "LC_ALL": locale}
                label = f"{case}; locale {locale}"
                gnu = gnu_records(
                    measure(f"GNU Readline ({label})", probe, prefix_case, prefix_env),
                    expected_library,
                )
                sushline = sushline_records(
                    measure(f"Sushline ({label})", harness, prefix_case, prefix_env)
                )
                require(gnu == expected, f"GNU Readline ({label}): expected {expected!r}, got {gnu!r}")
                require(sushline == expected, f"Sushline ({label}): expected {expected!r}, got {sushline!r}")

        x, ff, aa, a9 = (b"\xff\xc3" + tail for tail in (b"x", b"\xff", b"\xaa", b"\xa9"))
        prefix_cases = (
            ("split scalar", (b"\xc3\xa9", b"\xc3\xaa"), b"\xc3", b""),
            ("split three-byte scalar", (b"\xe2\x82\xac", b"\xe2\x82\xbd"), b"\xe2\x82", b""),
            ("split four-byte scalar", (b"\xf0\x9f\x98\x80", b"\xf0\x9f\x98\x83"), b"\xf0\x9f\x98", b""),
            ("split scalar after raw byte", (a9, aa), b"\xff\xc3", b"\xff"),
            ("two valid completions among three", (a9, aa, ff), b"\xff\xc3", b"\xff"),
            ("mixed pair after raw byte", (a9, ff), b"\xff\xc3", b"\xff"),
            ("one valid completion among three", (a9, ff, x), b"\xff\xc3", b"\xff"),
            ("invalid continuations", (b"\xc3x", b"\xc3y"), b"\xc3", b""),
            ("candidate ends at lead byte", (b"\xc3", b"\xc3\xa9"), b"\xc3", b""),
        )
        for case in prefix_cases:
            check_prefix_case(*case)
        for i, suffixes in enumerate(permutations((x, ff, aa, a9)), 1):
            check_prefix_case(f"two valid completions among four {i}", suffixes, b"\xff\xc3", b"\xff")

        # Generators preserve the exact input order and can repeat candidates.
        def check_generated_case(case, locale, fixture, candidates, expected):
            label = f"{case}; locale {locale}"
            locale_env = {**env, "LC_ALL": locale}
            gnu_env = {**locale_env, "READLINE_PROBE_GENERATED_MATCHES": fixture}
            sushline_env = {**locale_env, "SUSHLINE_FILENAME_COMPLETIONS": b"\n".join(candidates)}
            gnu = gnu_records(
                measure(f"GNU Readline ({label})", probe, no_candidates, gnu_env), expected_library
            )
            sushline = sushline_records(
                measure(f"Sushline ({label})", harness, no_candidates, sushline_env)
            )
            require(gnu == expected, f"GNU Readline ({label}): expected {expected!r}, got {gnu!r}")
            require(sushline == expected, f"Sushline ({label}): expected {expected!r}, got {sushline!r}")

        repeated = (b"./match-\xc3\xa9", b"./match-\xc3x", b"./match-\xc3\xaa", b"./match-\xc3\xa9")
        rows = b"./match-\xc3x\n./match-\xc3\xa9\n./match-\xc3\xaa\n"
        equal_scalar = (b"./match-\xc3\xa9x", b"./match-\xc3\xa9y", b"./match-\xc3x", b"./match-\xc3\xff")
        equal_scalar_expected = (
            b"5\n./mat\n6:11\n./match-\xc3\n"
            b"./match-\xc3x\n./match-\xc3\xa9x\n./match-\xc3\xa9y\n./match-\xc3\xff\n"
        )
        for locale, prefix in (("C", b"./match-\xc3"), ("C.UTF-8", b"./match-")):
            expected = b"4\n./mat\n6:11\n" + prefix + b"\n" + rows
            check_generated_case("duplicate in generated sequence", locale, "duplicate", repeated, expected)
            check_generated_case(
                "two copies of one filename candidate", locale, "single",
                (b"./match-file", b"./match-file"), single_expected,
            )
            check_generated_case(
                "adjacent equal scalars before malformed candidates", locale, "equal-scalar",
                equal_scalar, equal_scalar_expected,
            )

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
            special_expected = (
                b"5\n./mat\n6:11\n./match-\n"
                b"./match-fifo|\n./match-link-dir@\n"
                b"./match-link-file@\n./match-socket=\n"
            )
            for setting in ("off", "on"):
                case = f"mark-symlinked-directories {setting}"
                inputrc.write_text(f"{config}set {case}\n", encoding="ascii")
                gnu_label = f"GNU Readline ({case})"
                sushline_label = f"Sushline ({case})"
                gnu = gnu_records(measure(gnu_label, probe, special, env), expected_library)
                sushline = sushline_records(measure(sushline_label, harness, special, env))
                require(gnu == special_expected, f"{gnu_label}: unexpected complete block {gnu!r}")
                require(
                    sushline == special_expected,
                    f"{sushline_label}: unexpected complete block {sushline!r}",
                )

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
            b"./match-fifo",
            b"./match-file",
            b"./match-link-dir",
            b"./match-link-file",
            b"./match-run",
            b"./match-socket",
        )
        matrix_errors = []
        both_off_expected = (
            b"8\n./mat\n6:11\n./match-\n"
            b"./match-dir\n./match-fifo\n./match-file\n"
            b"./match-link-dir\n./match-link-file\n"
            b"./match-run\n./match-socket\n"
        )
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.bind(str(matrix / "match-socket"))
            for visible_stats, mark_directories in (
                ("off", "off"),
                ("off", "on"),
                ("on", "off"),
            ):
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
                    if (visible_stats, mark_directories) == ("off", "off"):
                        if gnu != both_off_expected:
                            matrix_errors.append(
                                f"GNU Readline ({label}): unexpected complete block {gnu!r}"
                            )
                        if sushline != both_off_expected:
                            matrix_errors.append(
                                f"Sushline ({label}): unexpected complete block {sushline!r}"
                            )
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

        links = root / "link-colors"
        links.mkdir()
        (links / "target-dir").mkdir()
        for target, mode in (("target-file", 0o644), ("target-exec", 0o755)):
            (links / target).touch()
            (links / target).chmod(mode)
        targets = {
            "match-dir": "target-dir", "match-exec": "target-exec",
            "match-file": "target-file", "match-missing": "missing",
        }
        for name, target in targets.items():
            (links / name).symlink_to(target)
        # Use the display command, not export-completions, to exercise terminal colors.
        # Pin directory marking so only visible-stats markers follow the labels.
        inputrc.write_text(
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set colored-stats on\n'
            'set mark-directories off\n'
            'set mark-symlinked-directories off\n'
            '"\\C-o": possible-completions\n',
            encoding="ascii",
        )
        color_env = {**env, "TERM": "xterm", "LS_COLORS": "ln=target:fi=31:ex=32:di=34:or=35:mi=36"}
        styles = {
            "match-dir": "34",
            "match-exec": "32",
            "match-file": "31",
            "match-missing": "35",
        }
        label = "GNU Readline (colored stats; ln=target)"
        output = gnu_output(measure(label, probe, links, color_env), expected_library)
        check_gnu_colored_listing(
            output,
            targets,
            "@",
            label,
            color_env["LS_COLORS"],
            expected_styles=styles,
        )
        sushline_label = "Sushline (colored stats; ln=target)"
        sushline_output = measure(sushline_label, harness, links, color_env)
        check_sushline_colored_listing(
            sushline_output,
            targets,
            "@",
            sushline_label,
            expected_styles=styles,
        )

        sticky_links = root / "ln-target-sticky-mode"
        sticky_links.mkdir()
        sticky_target = sticky_links / "target-sticky-dir"
        sticky_target.mkdir()
        sticky_target.chmod(0o1777)
        plain_dir_target = sticky_links / "target-plain-dir"
        plain_dir_target.mkdir()
        plain_dir_target.chmod(0o755)
        for name, target in (
            ("match-sticky-target", "target-sticky-dir"),
            ("match-plain-dir-target", "target-plain-dir"),
        ):
            (sticky_links / name).symlink_to(target)

        setuid_links = root / "ln-target-setuid-mode"
        setuid_links.mkdir()
        setuid_target = setuid_links / "target-setuid-exec"
        setuid_target.touch()
        setuid_target.chmod(0o4755)
        plain_exec_target = setuid_links / "target-plain-exec"
        plain_exec_target.touch()
        plain_exec_target.chmod(0o755)
        for name, target in (
            ("match-setuid-target", "target-setuid-exec"),
            ("match-plain-exec-target", "target-plain-exec"),
        ):
            (setuid_links / name).symlink_to(target)

        setgid_links = root / "ln-target-setgid-mode"
        setgid_links.mkdir()
        setgid_targets = {
            "target-plain-exec": 0o755,
            "target-setgid-exec": 0o2755,
            "target-both-exec": 0o6755,
        }
        for target_name, mode in setgid_targets.items():
            target = setgid_links / target_name
            target.touch()
            target.chmod(mode)
            require(
                stat.S_IMODE(target.stat().st_mode) == mode,
                f"setgid target {target_name} does not carry mode {mode:04o}",
            )
        setgid_links_by_name = {
            "match-plain-exec-target": "target-plain-exec",
            "match-setgid-target": "target-setgid-exec",
            "match-both-target": "target-both-exec",
        }
        for name, target in setgid_links_by_name.items():
            (setgid_links / name).symlink_to(target)
        setgid_names = tuple(setgid_links_by_name)

        setid_mode_links = root / "ln-target-setid-mode-bits"
        setid_mode_links.mkdir()
        setid_mode_targets = {
            "target-plain-exec": 0o755,
            "target-plain-restricted-exec": 0o750,
            "target-plain-nonexec": 0o644,
            "target-setuid-exec": 0o4755,
            "target-setuid-restricted-exec": 0o4750,
            "target-setuid-nonexec": 0o4644,
            "target-setgid-exec": 0o2755,
            "target-setgid-restricted-exec": 0o2750,
            "target-both-exec": 0o6755,
            "target-both-restricted-exec": 0o6750,
        }
        for target_name, mode in setid_mode_targets.items():
            target = setid_mode_links / target_name
            target.touch()
            target.chmod(mode)
            require(
                stat.S_IMODE(target.stat().st_mode) == mode,
                f"set-ID target {target_name} does not carry mode {mode:04o}",
            )
        setid_mode_links_by_name = {
            "match-plain-exec-target": "target-plain-exec",
            "match-plain-restricted-exec-target": "target-plain-restricted-exec",
            "match-plain-nonexec-target": "target-plain-nonexec",
            "match-setuid-exec-target": "target-setuid-exec",
            "match-setuid-restricted-exec-target": "target-setuid-restricted-exec",
            "match-setuid-nonexec-target": "target-setuid-nonexec",
            "match-setgid-exec-target": "target-setgid-exec",
            "match-setgid-restricted-exec-target": "target-setgid-restricted-exec",
            "match-both-exec-target": "target-both-exec",
            "match-both-restricted-exec-target": "target-both-restricted-exec",
        }
        for name, target in setid_mode_links_by_name.items():
            (setid_mode_links / name).symlink_to(target)
        setid_mode_names = tuple(setid_mode_links_by_name)

        # Measure target modes and fallback maps against pinned GNU before
        # running paired Sushline assertions; record every GNU SGR in the log.
        sticky_names = ("match-sticky-target", "match-plain-dir-target")
        mode_target_cases = (
            (
                "sticky directory target",
                "ln=target:di=36:tw=32",
                sticky_links,
                sticky_names,
            ),
            (
                "setuid executable target",
                "ln=target:ex=35:su=31",
                setuid_links,
                ("match-setuid-target", "match-plain-exec-target"),
            ),
            (
                "setuid executable target, su absent",
                "ln=target",
                setuid_links,
                ("match-setuid-target", "match-plain-exec-target"),
            ),
            (
                "setuid executable target, su absent with ex override",
                "ln=target:ex=35",
                setuid_links,
                ("match-setuid-target", "match-plain-exec-target"),
            ),
            (
                "setuid executable target, su empty",
                "ln=target:ex=35:su=",
                setuid_links,
                ("match-setuid-target", "match-plain-exec-target"),
            ),
            (
                "setuid executable target, su reset zero",
                "ln=target:ex=35:su=0",
                setuid_links,
                ("match-setuid-target", "match-plain-exec-target"),
            ),
            (
                "setuid executable target, su reset double zero",
                "ln=target:ex=35:su=00",
                setuid_links,
                ("match-setuid-target", "match-plain-exec-target"),
            ),
            (
                "setgid executable target, sg and su absent",
                "ln=target:ex=35",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, sg and su empty",
                "ln=target:ex=35:sg=:su=",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, sg and su reset zero",
                "ln=target:ex=35:sg=0:su=00",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, su empty and sg absent",
                "ln=target:ex=35:su=",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, su reset double zero and sg absent",
                "ln=target:ex=35:su=00",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, sg active and su absent",
                "ln=target:ex=35:sg=31",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, sg active and su empty",
                "ln=target:ex=35:sg=31:su=",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, sg active and su reset zero",
                "ln=target:ex=35:sg=31:su=0",
                setgid_links,
                setgid_names,
            ),
            (
                "setgid executable target, sg reset zero and su active",
                "ln=target:ex=35:sg=0:su=33",
                setgid_links,
                setgid_names,
            ),
            (
                "set-ID target mode-bit classification",
                "ln=target:su=31:sg=33:ex=35:fi=34",
                setid_mode_links,
                setid_mode_names,
            ),
            (
                "special executable target fallback, empty ex",
                "ln=target:ex=:sg=:su=",
                setgid_links,
                setgid_names,
            ),
            (
                "special executable target fallback, target ex sentinel",
                "ln=target:ex=target:sg=:su=",
                setgid_links,
                setgid_names,
            ),
            (
                "sticky directory target, tw absent",
                "ln=target:di=36",
                sticky_links,
                sticky_names,
            ),
            (
                "sticky directory target, tw empty",
                "ln=target:di=36:tw=",
                sticky_links,
                sticky_names,
            ),
            (
                "sticky directory target, empty tw falls to ow",
                "ln=target:di=36:tw=:ow=33",
                sticky_links,
                sticky_names,
            ),
            (
                "sticky directory target, empty tw and ow fall to st",
                "ln=target:di=36:tw=:ow=:st=35",
                sticky_links,
                sticky_names,
            ),
            (
                "sticky directory target, empty tw, ow, and st fall to di",
                "ln=target:di=36:tw=:ow=:st=",
                sticky_links,
                sticky_names,
            ),
        )
        pinned_setid_target_styles = {
            "match-plain-exec-target": "35",
            "match-plain-restricted-exec-target": "35",
            "match-plain-nonexec-target": "34",
            "match-setuid-exec-target": "31",
            "match-setuid-restricted-exec-target": "31",
            "match-setuid-nonexec-target": "31",
            "match-setgid-exec-target": "33",
            "match-setgid-restricted-exec-target": "33",
            "match-both-exec-target": "31",
            "match-both-restricted-exec-target": "31",
        }
        measured_mode_targets = []
        for case, color_spec, links, names in mode_target_cases:
            mode_target_env = {**color_env, "LS_COLORS": color_spec}
            label = f"GNU Readline (colored stats; ln=target {case})"
            output = gnu_output(
                measure(label, probe, links, mode_target_env),
                expected_library,
            )
            styles = {name: filename_sgr_style(output, name) for name in names}
            if case == "set-ID target mode-bit classification":
                require(
                    styles == pinned_setid_target_styles,
                    f"{label}: GNU target SGRs {styles!r} differ from pinned p6 styles "
                    f"{pinned_setid_target_styles!r}",
                )
            for name, style in styles.items():
                print(f"{label}: {name} target SGR={style!r}")
            check_gnu_colored_listing(
                output,
                names,
                "@",
                label,
                color_spec,
                expected_styles=styles,
            )
            measured_mode_targets.append((case, mode_target_env, links, names, styles))

        for case, mode_target_env, links, names, styles in measured_mode_targets:
            sushline_label = f"Sushline (colored stats; ln=target {case})"
            sushline_output = measure(sushline_label, harness, links, mode_target_env)
            check_sushline_colored_listing(
                sushline_output,
                names,
                "@",
                sushline_label,
                expected_styles=styles,
            )
            for name in names:
                print(
                    f"{sushline_label}: {name} "
                    f"target SGR={filename_sgr_style(sushline_output, name)!r}"
                )

        setuid_suffix_links = root / "ln-target-setuid-suffix"
        setuid_suffix_links.mkdir()
        for target_name in ("target-setuid.bin", "target-setuid.txt"):
            target = setuid_suffix_links / target_name
            target.touch()
            target.chmod(0o4755)
            require(
                stat.S_IMODE(target.stat().st_mode) == 0o4755,
                f"setuid suffix target {target_name} does not carry mode 04755",
            )
        setuid_suffix_targets = {
            "match-link-suffix.txt": "target-setuid.bin",
            "match-target-suffix": "target-setuid.txt",
        }
        for name, target in setuid_suffix_targets.items():
            (setuid_suffix_links / name).symlink_to(target)
        setuid_suffix_names = tuple(setuid_suffix_targets)
        setuid_suffix_colors = "ln=target:ex=35:su=31:*.txt=32"
        setuid_suffix_env = {**color_env, "LS_COLORS": setuid_suffix_colors}
        label = "GNU Readline (colored stats; ln=target setuid suffix precedence)"
        output = gnu_output(
            measure(label, probe, setuid_suffix_links, setuid_suffix_env),
            expected_library,
        )
        setuid_suffix_styles = {
            "match-link-suffix.txt": "31",
            "match-target-suffix": "31",
        }
        for name, style in setuid_suffix_styles.items():
            print(f"{label}: {name} SGR={style!r}")
            require_link_target_style(output, name, style, label)
        check_gnu_colored_listing(
            output,
            setuid_suffix_names,
            "@",
            label,
            setuid_suffix_colors,
            expected_styles=setuid_suffix_styles,
        )

        sushline_label = "Sushline (colored stats; ln=target setuid suffix precedence)"
        sushline_output = measure(
            sushline_label, harness, setuid_suffix_links, setuid_suffix_env
        )
        check_sushline_colored_listing(
            sushline_output,
            setuid_suffix_names,
            "@",
            sushline_label,
            expected_styles=setuid_suffix_styles,
        )
        for name, style in setuid_suffix_styles.items():
            require_link_target_style(sushline_output, name, style, sushline_label)
            print(
                f"{sushline_label}: {name} SGR="
                f"{filename_sgr_style(sushline_output, name)!r}"
            )

        setgid_colors = "ln=target:ex=35:sg=31:su=33"
        setgid_env = {**color_env, "LS_COLORS": setgid_colors}
        label = "GNU Readline (colored stats; ln=target setgid target modes)"
        output = gnu_output(
            measure(label, probe, setgid_links, setgid_env), expected_library
        )
        setgid_styles = {
            "match-plain-exec-target": "35",
            "match-setgid-target": "31",
            "match-both-target": "33",
        }
        for name, style in setgid_styles.items():
            print(f"{label}: {name} SGR={style!r}")
            require_link_target_style(output, name, style, label)
        check_gnu_colored_listing(
            output, setgid_names, "@", label, setgid_colors,
            expected_styles=setgid_styles,
        )

        sushline_label = "Sushline (colored stats; ln=target setgid target modes)"
        sushline_output = measure(
            sushline_label, harness, setgid_links, setgid_env
        )
        check_sushline_colored_listing(
            sushline_output, setgid_names, "@", sushline_label,
            expected_styles=setgid_styles,
        )
        for name, style in setgid_styles.items():
            require_link_target_style(sushline_output, name, style, sushline_label)
            print(
                f"{sushline_label}: {name} SGR="
                f"{filename_sgr_style(sushline_output, name)!r}"
            )

        block_links = root / "block-device-link-colors"
        block_links.mkdir()
        (block_links / "match-block-link").symlink_to(block_node)
        block_link_env = {**color_env, "LS_COLORS": "ln=target:bd=32"}
        block_link_names = ("match-block-link",)
        block_link_styles = {"match-block-link": "32"}
        label = "GNU Readline (colored stats; ln=target block device)"
        output = gnu_output(measure(label, probe, block_links, block_link_env), expected_library)
        check_gnu_colored_listing(
            output,
            block_link_names,
            "@",
            label,
            block_link_env["LS_COLORS"],
            expected_styles=block_link_styles,
        )
        sushline_label = "Sushline (colored stats; ln=target block device)"
        sushline_output = measure(sushline_label, harness, block_links, block_link_env)
        check_sushline_colored_listing(
            sushline_output,
            block_link_names,
            "@",
            sushline_label,
            expected_styles=block_link_styles,
        )

        for case, color_spec in (
            ("default block-device target color", "ln=target"),
            ("empty block-device target color", "ln=target:bd="),
        ):
            env = {**color_env, "LS_COLORS": color_spec}
            gnu_label = f"GNU Readline ({case})"
            gnu_stdout = gnu_output(
                measure(gnu_label, probe, block_links, env), expected_library
            )
            style = filename_sgr_style(gnu_stdout, block_link_names[0])
            print(f"{gnu_label}: measured target SGR={style!r}")
            check_gnu_colored_listing(
                gnu_stdout, block_link_names, "@", gnu_label, color_spec
            )
            require_link_target_style(gnu_stdout, block_link_names[0], style, gnu_label)

            sushline_label = f"Sushline ({case})"
            sushline_stdout = measure(sushline_label, harness, block_links, env)
            check_sushline_colored_listing(
                sushline_stdout, block_link_names, "@", sushline_label
            )
            require_link_target_style(
                sushline_stdout, block_link_names[0], style, sushline_label
            )

        directories = root / "escaped-class-color"
        directories.mkdir()
        names = ("match-one", "match-two")
        for name in names:
            (directories / name).mkdir()
        directory_env = {**color_env, "LS_COLORS": r"di=31\:1"}
        require(
            directory_env["LS_COLORS"].encode() == b"di=31\x5c:1",
            "Escaped-class LS_COLORS must contain exactly one backslash before the colon",
        )
        styles = {"match-one": "31:1", "match-two": "31:1"}
        label = "GNU Readline (colored stats; escaped colon in di)"
        output = gnu_output(measure(label, probe, directories, directory_env), expected_library)
        check_gnu_colored_listing(
            output,
            names,
            "/",
            label,
            directory_env["LS_COLORS"],
            expected_styles=styles,
        )
        sushline_label = "Sushline (colored stats; escaped colon in di)"
        sushline_output = measure(sushline_label, harness, directories, directory_env)
        check_sushline_colored_listing(
            sushline_output,
            names,
            "/",
            sushline_label,
            expected_styles=styles,
        )

        suffix_links = root / "ln-target-suffix"
        suffix_links.mkdir()
        (suffix_links / "target.txt").touch()
        (suffix_links / "target.bin").touch()
        targets = {
            "match-target-suffix": "target.txt",
            "match-class": "target.bin",
            "match-link-suffix.txt": "target.bin",
            "match-both-suffixes.txt": "target.txt",
        }
        for name, target in targets.items():
            (suffix_links / name).symlink_to(target)
        unmarked_candidate = "match-unmarked-control"
        (suffix_links / unmarked_candidate).touch()
        # Keep visible-link and target suffixes independent, with a class-only control.
        suffix_env = {**color_env, "LS_COLORS": "ln=target:*.txt=32:fi=31"}
        styles = {
            "match-class": "31",
            "match-target-suffix": "31",
            "match-link-suffix.txt": "32",
            "match-both-suffixes.txt": "32",
            "match-unmarked-control": "31",
        }
        label = "GNU Readline (colored stats; ln=target suffix)"
        output = gnu_output(measure(label, probe, suffix_links, suffix_env), expected_library)
        check_gnu_colored_listing(
            output,
            targets,
            "@",
            label,
            suffix_env["LS_COLORS"],
            expected_styles=styles,
            expected_unmarked=(unmarked_candidate,),
        )

        sushline_label = "Sushline (colored stats; ln=target suffix)"
        sushline_output = measure(sushline_label, harness, suffix_links, suffix_env)
        check_sushline_colored_listing(
            sushline_output,
            targets,
            "@",
            sushline_label,
            expected_styles=styles,
            expected_unmarked=(unmarked_candidate,),
        )

        # Measure directory-class versus suffix precedence without assuming p6's style.
        directory_suffix_case = root / "directory-suffix-precedence"
        directory_suffix_case.mkdir()
        directory_match = directory_suffix_case / "match-dir.txt"
        directory_match.mkdir()
        directory_match.chmod(0o755)
        file_match = directory_suffix_case / "match-file.txt"
        file_match.touch()
        file_match.chmod(0o644)
        directory_suffix_colors = "di=36:*.txt=32"
        directory_suffix_env = {
            **color_env, "LS_COLORS": directory_suffix_colors,
        }
        directory_suffix_names = ("match-dir.txt",)
        directory_suffix_unmarked = ("match-file.txt",)
        directory_suffix_styles = {"match-dir.txt": "36", "match-file.txt": "32"}
        label = "GNU Readline (colored stats; directory suffix precedence)"
        output = gnu_output(
            measure(label, probe, directory_suffix_case, directory_suffix_env),
            expected_library,
        )
        check_gnu_colored_listing(
            output, directory_suffix_names, "/", label, directory_suffix_colors,
            expected_styles=directory_suffix_styles,
            expected_unmarked=directory_suffix_unmarked,
        )
        for name in directory_suffix_names + directory_suffix_unmarked:
            print(f"{label}: {name} SGR={filename_sgr_style(output, name)!r}")
        sushline_label = "Sushline (colored stats; directory suffix precedence)"
        sushline_output = measure(
            sushline_label, harness, directory_suffix_case, directory_suffix_env,
        )
        check_sushline_colored_listing(
            sushline_output, directory_suffix_names, "/", sushline_label,
            expected_styles=directory_suffix_styles,
            expected_unmarked=directory_suffix_unmarked,
        )
        for name in directory_suffix_names + directory_suffix_unmarked:
            print(
                f"{sushline_label}: {name} "
                f"SGR={filename_sgr_style(sushline_output, name)!r}"
            )

        # Paired p6 suffix-precedence matrix for plain/sticky directories and a
        # regular-file control; each implementation is checked against the pinned
        # GNU SGR styles, directory markers, and accepted line.
        sticky_suffix_match = directory_suffix_case / "match-sticky.txt"
        sticky_suffix_match.mkdir()
        sticky_suffix_match.chmod(0o1777)
        require(
            stat.S_IMODE(sticky_suffix_match.stat().st_mode) == 0o1777,
            "sticky suffix fixture match-sticky.txt does not carry mode 01777",
        )
        sticky_suffix_dirs = ("match-dir.txt", "match-sticky.txt")
        sticky_suffix_files = ("match-file.txt",)
        suffix_styles = {
            "di=36:*.txt=32": {
                "match-dir.txt": "36",
                "match-sticky.txt": "30;42",
                "match-file.txt": "32",
            },
            "*.txt=32": {
                "match-dir.txt": "01;34",
                "match-sticky.txt": "30;42",
                "match-file.txt": "32",
            },
            "di=:*.txt=32": {
                "match-dir.txt": "",
                "match-sticky.txt": "30;42",
                "match-file.txt": "32",
            },
            "di=36:tw=:ow=:st=:*.txt=32": {
                "match-dir.txt": "36",
                "match-sticky.txt": "36",
                "match-file.txt": "32",
            },
        }
        for suffix_colors, expected_styles in suffix_styles.items():
            gnu_suffix_label = (
                "GNU Readline (colored stats; directory suffix sticky "
                f"{suffix_colors})"
            )
            gnu_suffix_stdout = gnu_output(
                measure(
                    gnu_suffix_label, probe, directory_suffix_case,
                    {**color_env, "LS_COLORS": suffix_colors},
                ),
                expected_library,
            )
            check_gnu_colored_listing(
                gnu_suffix_stdout, sticky_suffix_dirs, "/", gnu_suffix_label,
                suffix_colors, expected_styles=expected_styles,
                expected_unmarked=sticky_suffix_files,
            )
            for name in sticky_suffix_dirs + sticky_suffix_files:
                gnu_sgr = filename_sgr_style(gnu_suffix_stdout, name)
                gnu_slash = filename_marker_follows_reset(gnu_suffix_stdout, name, "/")
                require(
                    gnu_slash == (name in sticky_suffix_dirs),
                    f"{gnu_suffix_label}: unexpected slash placement for {name}",
                )
                print(
                    f"{gnu_suffix_label}: {name} SGR={gnu_sgr!r} "
                    f"slash_follows_reset={gnu_slash!r}"
                )
            sushline_suffix_label = (
                "Sushline (colored stats; directory suffix sticky "
                f"{suffix_colors})"
            )
            sushline_suffix_stdout = measure(
                sushline_suffix_label, harness, directory_suffix_case,
                {**color_env, "LS_COLORS": suffix_colors},
            )
            check_sushline_colored_listing(
                sushline_suffix_stdout, sticky_suffix_dirs, "/",
                sushline_suffix_label, expected_styles=expected_styles,
                expected_unmarked=sticky_suffix_files,
            )
            for name in sticky_suffix_dirs + sticky_suffix_files:
                sushline_sgr = filename_sgr_style(sushline_suffix_stdout, name)
                sushline_slash = filename_marker_follows_reset(
                    sushline_suffix_stdout, name, "/"
                )
                require(
                    sushline_slash == (name in sticky_suffix_dirs),
                    f"{sushline_suffix_label}: unexpected slash placement for {name}",
                )
                print(
                    f"{sushline_suffix_label}: {name} SGR={sushline_sgr!r} "
                    f"slash_follows_reset={sushline_slash!r}"
                )

        default_links = root / "ln-target-default-classes"
        default_links.mkdir()
        (default_links / "target-dir").mkdir()
        (default_links / "target-file").touch()
        target_exec = default_links / "target-exec"
        target_exec.touch()
        target_exec.chmod(0o755)
        os.mkfifo(default_links / "target-fifo")
        targets = {
            "match-dir-one": "target-dir",
            "match-dir-two": "target-dir",
            "match-file": "target-file",
            "match-exec": "target-exec",
            "match-fifo": "target-fifo",
            "match-char": "/dev/null",
        }
        for name, target in targets.items():
            (default_links / name).symlink_to(target)
        unmarked_candidate = "match-unmarked-control"
        (default_links / unmarked_candidate).touch()
        # Leave `fi` absent so the regular-file target stays a no-style control.
        for colors, label_suffix in (
            ("ln=target", "absent target classes"),
            ("ln=target:di=:ex=:pi=:cd=", "empty target classes"),
        ):
            default_env = {**color_env, "LS_COLORS": colors}
            label = f"GNU Readline (colored stats; ln=target {label_suffix})"
            output = gnu_output(
                measure(label, probe, default_links, default_env), expected_library
            )
            # p6 emits no SGR prefix for `ex=` here; other explicit-empty
            # target classes emit the empty SGR sequence.
            target_styles = (
                {
                    "match-dir-one": "01;34",
                    "match-dir-two": "01;34",
                    "match-exec": "01;32",
                    "match-fifo": "33",
                    "match-char": "01;33",
                }
                if colors == "ln=target"
                else {
                    "match-dir-one": "",
                    "match-dir-two": "",
                    "match-exec": None,
                    "match-fifo": "",
                    "match-char": "",
                }
            )
            check_gnu_colored_listing(
                output,
                targets,
                "@",
                label,
                colors,
                expected_styles=target_styles,
                expected_unstyled=("match-file", unmarked_candidate),
                expected_unmarked=(unmarked_candidate,),
            )
            sushline_label = f"Sushline (colored stats; ln=target {label_suffix})"
            sushline_output = measure(sushline_label, harness, default_links, default_env)
            check_sushline_colored_listing(
                sushline_output,
                targets,
                "@",
                sushline_label,
                expected_unstyled=("match-file", unmarked_candidate),
                expected_styles=target_styles,
                expected_unmarked=(unmarked_candidate,),
            )

        for colors, style, label_suffix in (
            ("bd=32", "32", "explicit class"),
            ("", "01;33", "default class"),
            ("bd=", "", "explicitly empty class"),
        ):
            block_env = {**color_env, "LS_COLORS": colors}
            label = f"GNU Readline (block-device stats; {label_suffix})"
            output = gnu_output(
                measure(label, probe, block_device, block_env), expected_library
            )
            check_gnu_colored_listing(
                output,
                ("match-block",),
                "#",
                label,
                colors,
                expected_styles={"match-block": style},
            )
            sushline_label = f"Sushline (block-device stats; {label_suffix})"
            sushline_output = measure(sushline_label, harness, block_device, block_env)
            check_sushline_colored_listing(
                sushline_output,
                ("match-block",),
                "#",
                sushline_label,
                expected_styles={"match-block": style},
            )

        sticky = root / "sticky-directory-colors"
        sticky.mkdir()
        sticky_fixtures = (
            ("match-plain", 0o755),
            ("match-tw", 0o1777),
            ("match-ow", 0o0777),
            ("match-st", 0o1700),
        )
        for name, mode in sticky_fixtures:
            (sticky / name).mkdir()
            (sticky / name).chmod(mode)
        for name, mode in sticky_fixtures:
            require(
                stat.S_IMODE((sticky / name).stat().st_mode) == mode,
                f"sticky fixture {name} does not carry mode {mode:o}",
            )
        # Measured GNU Readline 8.3 p6 matrix: 0755 is di, 1777 is tw,
        # 0777 is ow, and 1700 is st. Both listings keep `/` outside the
        # color span and accept `probe ./mat`.
        sticky_colors = "di=34:tw=32:ow=33:st=35"
        sticky_styles = {
            "match-plain": "34",
            "match-tw": "32",
            "match-ow": "33",
            "match-st": "35",
        }
        inputrc.write_text(
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set colored-stats on\n'
            'set mark-directories off\n'
            'set mark-symlinked-directories off\n'
            '"\\C-o": possible-completions\n',
            encoding="ascii",
        )
        sticky_names = tuple(name for name, _ in sticky_fixtures)
        gnu_label = "GNU Readline (colored stats; sticky directory classes)"
        gnu_stdout = gnu_output(
            measure(
                gnu_label, probe, sticky, {**color_env, "LS_COLORS": sticky_colors}
            ),
            expected_library,
        )
        check_gnu_colored_listing(
            gnu_stdout,
            sticky_names,
            "/",
            gnu_label,
            sticky_colors,
            expected_styles=sticky_styles,
        )
        sushline_label = "Sushline (colored stats; sticky directory classes)"
        sushline_stdout = measure(
            sushline_label, harness, sticky, {**color_env, "LS_COLORS": sticky_colors}
        )
        check_sushline_colored_listing(
            sushline_stdout,
            sticky_names,
            "/",
            sushline_label,
            expected_styles=sticky_styles,
        )

        # Bounded fallback probes cover absent, explicitly empty, and empty
        # overall maps; mixed maps record or assert their pinned class fallbacks.
        for probe_colors, probe_suffix, probe_styles in (
            (
                "di=36",
                "special classes absent",
                {
                    "match-plain": "36",
                    "match-tw": "30;42",
                    "match-ow": "34;42",
                    "match-st": "37;44",
                },
            ),
            (
                "di=36:tw=:ow=:st=",
                "special classes explicitly empty",
                {name: "36" for name in sticky_names},
            ),
            (
                "",
                "empty overall",
                {
                    "match-plain": "01;34",
                    "match-tw": "30;42",
                    "match-ow": "34;42",
                    "match-st": "37;44",
                },
            ),
            (
                "di=36:tw=:ow=33:st=35",
                "mixed tw-empty",
                {
                    "match-plain": "36",
                    "match-tw": "33",
                    "match-ow": "33",
                    "match-st": "35",
                },
            ),
            (
                "di=36:tw=:ow=:st=35",
                "mixed tw-ow-empty",
                {
                    "match-plain": "36",
                    "match-tw": "35",
                    "match-ow": "36",
                    "match-st": "35",
                },
            ),
            (
                "di=36:tw=",
                "empty tw without ow or st",
                {
                    "match-plain": "36",
                    "match-tw": "34;42",
                    "match-ow": "34;42",
                    "match-st": "37;44",
                },
            ),
            (
                "di=36:tw=:ow=",
                "empty tw and ow without st",
                {
                    "match-plain": "36",
                    "match-tw": "37;44",
                    "match-ow": "36",
                    "match-st": "37;44",
                },
            ),
            (
                "di=36:tw=:st=35",
                "empty tw with ow absent and st configured",
                {
                    "match-plain": "36",
                    "match-tw": "34;42",
                    "match-ow": "34;42",
                    "match-st": "35",
                },
            ),
        ):
            gnu_probe_label = (
                f"GNU Readline (colored stats; sticky directory {probe_suffix})"
            )
            gnu_probe_stdout = gnu_output(
                measure(
                    gnu_probe_label,
                    probe,
                    sticky,
                    {**color_env, "LS_COLORS": probe_colors},
                ),
                expected_library,
            )
            check_gnu_colored_listing(
                gnu_probe_stdout,
                sticky_names,
                "/",
                gnu_probe_label,
                probe_colors,
                expected_styles=probe_styles,
            )
            for name in sticky_names:
                print(
                    f"{gnu_probe_label}: {name} "
                    f"SGR={filename_sgr_style(gnu_probe_stdout, name)!r}"
                )
            sushline_probe_label = (
                f"Sushline (colored stats; sticky directory {probe_suffix})"
            )
            sushline_probe_stdout = measure(
                sushline_probe_label,
                harness,
                sticky,
                {**color_env, "LS_COLORS": probe_colors},
            )
            check_sushline_colored_listing(
                sushline_probe_stdout,
                sticky_names,
                "/",
                sushline_probe_label,
                expected_styles=probe_styles,
            )
            for name in sticky_names:
                print(
                    f"{sushline_probe_label}: {name} "
                    f"SGR={filename_sgr_style(sushline_probe_stdout, name)!r}"
                )

        mode_case = root / "mode-class-colors"
        mode_case.mkdir()
        mode_fixtures = (
            ("match-plain", 0o755),
            ("match-setuid", 0o4755),
            ("match-setgid", 0o2755),
            ("match-both", 0o6755),
        )
        for name, mode in mode_fixtures:
            (mode_case / name).touch()
            (mode_case / name).chmod(mode)
        for name, mode in mode_fixtures:
            require(
                stat.S_IMODE((mode_case / name).stat().st_mode) == mode,
                f"mode fixture {name} does not carry mode {mode:o}",
            )
        inputrc.write_text(
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set colored-stats on\n'
            'set mark-directories off\n'
            'set mark-symlinked-directories off\n'
            '"\\C-o": possible-completions\n',
            encoding="ascii",
        )
        mode_colors = "fi=34:ex=32:su=33:sg=35"
        mode_names = tuple(name for name, _ in mode_fixtures)
        gnu_label = "GNU Readline (colored stats; mode classes)"
        gnu_stdout = gnu_output(
            measure(
                gnu_label, probe, mode_case, {**color_env, "LS_COLORS": mode_colors}
            ),
            expected_library,
        )
        mode_styles = {
            "match-plain": "32",
            "match-setuid": "33",
            "match-setgid": "35",
            "match-both": "33",
        }
        check_gnu_colored_listing(
            gnu_stdout,
            mode_names,
            "*",
            gnu_label,
            mode_colors,
            expected_styles=mode_styles,
        )
        for name in mode_names:
            print(
                f"{gnu_label}: {name} "
                f"SGR={filename_sgr_style(gnu_stdout, name)!r}"
            )
        sushline_label = "Sushline (colored stats; mode classes)"
        sushline_stdout = measure(
            sushline_label, harness, mode_case, {**color_env, "LS_COLORS": mode_colors}
        )
        check_sushline_colored_listing(
            sushline_stdout,
            mode_names,
            "*",
            sushline_label,
            expected_styles=mode_styles,
        )
        for name in mode_names:
            print(
                f"{sushline_label}: {name} "
                f"SGR={filename_sgr_style(sushline_stdout, name)!r}"
            )

        # Paired fallback probes: absent `su`/`sg` keeps built-in styles,
        # explicitly empty `su`/`sg` uses `ex`, and an empty map uses the
        # executable default with the same built-in specials. Assert listing
        # candidates, `*` markers, the accepted line, and each measured SGR
        # span on both implementations.
        for fallback_colors, fallback_label, fallback_styles in (
            (
                "ex=32",
                "su/sg classes absent",
                {
                    "match-plain": "32",
                    "match-setuid": "37;41",
                    "match-setgid": "30;43",
                    "match-both": "37;41",
                },
            ),
            (
                "ex=32:su=:sg=",
                "su/sg classes empty",
                {
                    "match-plain": "32",
                    "match-setuid": "32",
                    "match-setgid": "32",
                    "match-both": "32",
                },
            ),
            (
                "",
                "empty LS_COLORS",
                {
                    "match-plain": "01;32",
                    "match-setuid": "37;41",
                    "match-setgid": "30;43",
                    "match-both": "37;41",
                },
            ),
            (
                "ex=32:su=:sg=31",
                "mixed su-empty",
                {
                    "match-plain": "32",
                    "match-setuid": "32",
                    "match-setgid": "31",
                    "match-both": "31",
                },
            ),
            (
                "ex=32:su=",
                "empty su without sg",
                {
                    "match-both": "30;43",
                },
            ),
        ):
            gnu_label = f"GNU Readline (mode-class fallback; {fallback_label})"
            gnu_stdout = gnu_output(
                measure(
                    gnu_label, probe, mode_case,
                    {**color_env, "LS_COLORS": fallback_colors},
                ),
                expected_library,
            )
            check_gnu_colored_listing(
                gnu_stdout,
                mode_names,
                "*",
                gnu_label,
                fallback_colors,
                expected_styles=fallback_styles,
            )
            sushline_label = f"Sushline (mode-class fallback; {fallback_label})"
            sushline_stdout = measure(
                sushline_label, harness, mode_case,
                {**color_env, "LS_COLORS": fallback_colors},
            )
            check_sushline_colored_listing(
                sushline_stdout,
                mode_names,
                "*",
                sushline_label,
                expected_styles=fallback_styles,
            )
            for name in mode_names:
                print(
                    f"{gnu_label}: {name} "
                    f"SGR={filename_sgr_style(gnu_stdout, name)!r}"
                )
                print(
                    f"{sushline_label}: {name} "
                    f"SGR={filename_sgr_style(sushline_stdout, name)!r}"
                )

        # Bounded Linux `ca` fixture: p6 keeps the executable `ex` style
        # even for a capability-carrying file. Requires a valid v2
        # security.capability xattr; skip clearly if it cannot be verified.
        capability_case = root / "capability-colors"
        capability_case.mkdir()
        capability_control = capability_case / "match-plain"
        capability_candidate = capability_case / "match-ca"
        for path in (capability_control, capability_candidate):
            path.touch()
            path.chmod(0o755)
        capability_bytes = struct.pack("<IIIII", 0x02000001, 1, 0, 0, 0)
        capability_ready = False
        capability_skip = ""
        if sys.platform != "linux" or not hasattr(os, "setxattr"):
            capability_skip = (
                f"platform {sys.platform} lacks Linux security.capability support"
            )
        else:
            try:
                subprocess.run(
                    [
                        "sudo", "-n", "python3", "-c",
                        "import os,sys; os.setxattr(sys.argv[1], "
                        "'security.capability', bytes.fromhex(sys.argv[2]))",
                        str(capability_candidate), capability_bytes.hex(),
                    ],
                    check=True, timeout=5, capture_output=True,
                )
                observed = os.getxattr(capability_candidate, "security.capability")
                require(
                    observed == capability_bytes,
                    f"capability fixture did not read back valid v2 bytes {observed!r}",
                )
                for path in (capability_control, capability_candidate):
                    require(
                        stat.S_IMODE(path.stat().st_mode) == 0o755,
                        f"capability fixture {path.name} does not carry mode 755",
                    )
                capability_ready = True
            except (OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                detail = (
                    error.stderr.decode("utf-8", "replace").strip()
                    if isinstance(error, subprocess.CalledProcessError) and error.stderr
                    else str(error)
                )
                capability_skip = f"cannot create/read security.capability xattr: {detail}"
        if not capability_ready:
            print(f"capability ca fixture: SKIP ({capability_skip})")
        else:
            inputrc.write_text(
                'set enable-bracketed-paste off\n'
                'set visible-stats on\n'
                'set colored-stats on\n'
                'set mark-directories off\n'
                'set mark-symlinked-directories off\n'
                '"\\C-o": possible-completions\n',
                encoding="ascii",
            )
            ca_colors = "fi=34:ex=32:ca=33"
            ca_names = (capability_control.name, capability_candidate.name)
            ca_styles = {name: "32" for name in ca_names}
            gnu_label = "GNU Readline (colored stats; capability classes)"
            gnu_stdout = gnu_output(
                measure(
                    gnu_label, probe, capability_case,
                    {**color_env, "LS_COLORS": ca_colors},
                ),
                expected_library,
            )
            check_gnu_colored_listing(
                gnu_stdout, ca_names, "*", gnu_label, ca_colors,
                expected_styles=ca_styles,
            )
            for name in ca_names:
                print(
                    f"{gnu_label}: {name} "
                    f"SGR={filename_sgr_style(gnu_stdout, name)!r}"
                )
            sushline_label = "Sushline (colored stats; capability classes)"
            sushline_stdout = measure(
                sushline_label, harness, capability_case,
                {**color_env, "LS_COLORS": ca_colors},
            )
            check_sushline_colored_listing(
                sushline_stdout, ca_names, "*", sushline_label,
                expected_styles=ca_styles,
            )
            for name in ca_names:
                print(
                    f"{sushline_label}: {name} "
                    f"SGR={filename_sgr_style(sushline_stdout, name)!r}"
                )

        # Measure the pinned `mh` (multiple hard links) class independently for
        # regular and executable files. Keep the second link outside the candidate
        # prefix, and record each implementation's exact listing style.
        hardlink_inputrc = (
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set colored-stats on\n'
            'set mark-directories off\n'
            'set mark-symlinked-directories off\n'
            '"\\C-o": possible-completions\n'
        )
        inputrc.write_text(hardlink_inputrc, encoding="ascii")

        def measure_hardlink_case(
            case, mode, colors, marker, expected_styles,
            names=("match-hard", "match-single"),
        ):
            case.mkdir()
            hard = case / names[0]
            single = case / names[1]
            hard.touch()
            single.touch()
            if mode is not None:
                hard.chmod(mode)
                single.chmod(mode)
            anchor = case / "anchor-hard"
            os.link(hard, anchor)
            hard_info = hard.stat()
            single_info = single.stat()
            require(
                hard_info.st_nlink == 2 and single_info.st_nlink == 1,
                f"{case.name}: hard-link fixture counts are {hard_info.st_nlink} and {single_info.st_nlink}",
            )
            if mode is not None:
                require(
                    stat.S_IMODE(hard_info.st_mode) == mode
                    and stat.S_IMODE(single_info.st_mode) == mode,
                    f"{case.name}: executable fixture modes do not match {mode:o}",
                )
            label = f"GNU Readline (colored stats; {case.name})"
            gnu_stdout = gnu_output(
                measure(label, probe, case, {**color_env, "LS_COLORS": colors}),
                expected_library,
            )
            check_gnu_colored_listing(
                gnu_stdout, names, marker, label, colors,
                expected_styles=expected_styles,
            )
            for name in names:
                observed = filename_sgr_style(gnu_stdout, name)
                if expected_styles is not None and name in expected_styles:
                    style = expected_styles[name]
                    require(
                        observed == style,
                        f"{label}: {name} SGR {observed!r} did not match {style!r}",
                    )
                print(f"{label}: {name} SGR={observed!r}")
            sushline_label = f"Sushline (colored stats; {case.name})"
            sushline_stdout = measure(
                sushline_label, harness, case,
                {**color_env, "LS_COLORS": colors},
            )
            check_sushline_colored_listing(
                sushline_stdout, names, marker, sushline_label,
                expected_styles=expected_styles,
            )
            for name in names:
                observed = filename_sgr_style(sushline_stdout, name)
                if expected_styles is not None and name in expected_styles:
                    style = expected_styles[name]
                    require(
                        observed == style,
                        f"{sushline_label}: {name} SGR {observed!r} did not match {style!r}",
                    )
                print(f"{sushline_label}: {name} SGR={observed!r}")

        # Pinned GNU Readline 8.3 p6 `mh` matrix: a hard-linked regular file
        # uses `mh` while a single-link regular file uses `fi`; executables
        # keep `ex` with `*` markers even when hard-linked. Both listings keep
        # markers outside the SGR span and accept `probe ./mat`.
        measure_hardlink_case(
            root / "hardlink-regular-colors", None, "fi=34:mh=31", "",
            {"match-hard": "31", "match-single": "34"},
        )
        measure_hardlink_case(
            root / "hardlink-executable-colors", 0o755, "ex=32:mh=31", "*",
            {"match-hard": "32", "match-single": "32"},
        )
        suffix_names = ("match-hard.txt", "match-single.txt")
        for case_name, colors, styles in (
            ("hardlink-mh-absent", "fi=34", {
                "match-hard.txt": "34", "match-single.txt": "34",
            }),
            ("hardlink-mh-empty", "fi=34:mh=", {
                "match-hard.txt": "34", "match-single.txt": "34",
            }),
            ("hardlink-suffix-precedence", "fi=34:mh=31:*.txt=32", {
                "match-hard.txt": "31", "match-single.txt": "32",
            }),
            ("hardlink-mh-empty-suffix-measurement", "fi=34:mh=:*.txt=32", {
                "match-hard.txt": "32", "match-single.txt": "32",
            }),
        ):
            measure_hardlink_case(
                root / case_name, None, colors, "", styles, names=suffix_names,
            )
        # Measured GNU Readline 8.3 p6 treats exact reset `mh`/`su`
        # values `0`/`00` as inactive: suffix/`fi` and `ex` win.
        for reset in ("0", "00"):
            measure_hardlink_case(
                root / f"hardlink-mh-reset-{reset}", None,
                f"fi=34:mh={reset}:*.txt=32", "",
                {"match-hard.txt": "32", "match-single.txt": "32"},
                names=suffix_names,
            )
            measure_hardlink_case(
                root / f"setuid-su-reset-{reset}", 0o4755,
                f"ex=35:su={reset}", "*",
                {"match-setuid-hard": "35", "match-setuid-single": "35"},
                names=("match-setuid-hard", "match-setuid-single"),
            )
        for mode in (0o4755, 0o2755, 0o6755):
            measure_hardlink_case(
                root / f"hardlink-special-executable-{mode:o}", mode,
                "fi=34:mh=31:ex=32:su=33:sg=35", "*", None,
            )

        # Measured ow/st directory-suffix precedence: mode-0777 and mode-1700
        # directories carrying a `.txt` suffix against a regular-file control.
        # Each map asserts the pinned GNU SGR styles, slash placement, exact
        # candidates, and the accepted line on both implementations.
        ow_st_suffix_case = root / "ow-st-directory-suffix"
        ow_st_suffix_case.mkdir()
        for name, mode in (("match-ow.txt", 0o777), ("match-st.txt", 0o1700)):
            (ow_st_suffix_case / name).mkdir()
            (ow_st_suffix_case / name).chmod(mode)
        ow_st_suffix_file = ow_st_suffix_case / "match-file.txt"
        ow_st_suffix_file.touch()
        ow_st_suffix_file.chmod(0o644)
        for name, mode in (
            ("match-ow.txt", 0o777),
            ("match-st.txt", 0o1700),
            ("match-file.txt", 0o644),
        ):
            require(
                stat.S_IMODE((ow_st_suffix_case / name).stat().st_mode) == mode,
                f"ow/st suffix fixture {name} does not carry mode {mode:04o}",
            )
        inputrc.write_text(
            'set enable-bracketed-paste off\n'
            'set visible-stats on\n'
            'set colored-stats on\n'
            'set mark-directories off\n'
            'set mark-symlinked-directories off\n'
            '"\\C-o": possible-completions\n',
            encoding="ascii",
        )
        ow_st_suffix_dirs = ("match-ow.txt", "match-st.txt")
        ow_st_suffix_files = ("match-file.txt",)

        # Separate plain-directory control for the no-`di` empty-class probe.
        empty_ow_st_suffix_case = root / "ow-st-empty-without-di"
        empty_ow_st_suffix_case.mkdir()
        for name, mode in (
            ("match-plain.txt", 0o755),
            ("match-ow.txt", 0o777),
            ("match-st.txt", 0o1700),
        ):
            (empty_ow_st_suffix_case / name).mkdir()
            (empty_ow_st_suffix_case / name).chmod(mode)
        (empty_ow_st_suffix_case / "match-file.txt").touch()
        (empty_ow_st_suffix_case / "match-file.txt").chmod(0o644)
        for name, mode in (
            ("match-plain.txt", 0o755),
            ("match-ow.txt", 0o777),
            ("match-st.txt", 0o1700),
            ("match-file.txt", 0o644),
        ):
            require(
                stat.S_IMODE((empty_ow_st_suffix_case / name).stat().st_mode) == mode,
                f"empty ow/st fixture {name} does not carry mode {mode:04o}",
            )
        empty_ow_st_suffix_dirs = ("match-plain.txt", "match-ow.txt", "match-st.txt")
        empty_ow_st_suffix_files = ("match-file.txt",)

        ow_st_suffix_styles = {
            "di=36:ow=33:st=35:*.txt=32": {
                "match-ow.txt": "33",
                "match-st.txt": "35",
                "match-file.txt": "32",
            },
            "*.txt=32": {
                "match-ow.txt": "34;42",
                "match-st.txt": "37;44",
                "match-file.txt": "32",
            },
            "di=36:ow=:st=:*.txt=32": {
                "match-ow.txt": "36",
                "match-st.txt": "36",
                "match-file.txt": "32",
            },
            "di=36:tw=:ow=:st=:*.txt=32": {
                "match-ow.txt": "36",
                "match-st.txt": "36",
                "match-file.txt": "32",
            },
        }
        def measure_directory_color_case(
            case, directory_names, file_names, colors, label_prefix,
            expected_styles=None, collect_mismatches=False, marker="/",
        ):
            def check_or_collect(check, *args, **kwargs):
                try:
                    check(*args, **kwargs)
                except SystemExit as error:
                    if not collect_mismatches:
                        raise
                    matrix_errors.append(str(error))

            def require_or_collect(condition, message):
                if condition:
                    return
                if collect_mismatches:
                    matrix_errors.append(message)
                else:
                    require(condition, message)

            gnu_label = f"GNU Readline (colored stats; {label_prefix} {colors})"
            gnu_stdout = gnu_output(
                measure(
                    gnu_label, probe, case,
                    {**color_env, "LS_COLORS": colors},
                ),
                expected_library,
            )
            placement_key = {
                "/": "slash_follows_reset",
                "@": "at_follows_reset",
                "*": "star_follows_reset",
            }.get(marker, "marker_follows_reset")
            placement_desc = "slash" if marker == "/" else repr(marker)
            check_or_collect(
                check_gnu_colored_listing,
                gnu_stdout, directory_names, marker, gnu_label, colors,
                expected_styles=expected_styles,
                expected_unmarked=file_names,
            )
            gnu_styles = {}
            for name in directory_names + file_names:
                style = filename_sgr_style(gnu_stdout, name)
                placed = filename_marker_follows_reset(gnu_stdout, name, marker)
                require_or_collect(
                    placed == (name in directory_names),
                    f"{gnu_label}: unexpected {placement_desc} placement for {name}",
                )
                if name in file_names:
                    require_or_collect(
                        style == "32",
                        f"{gnu_label}: {name} SGR {style!r} did not match '32'",
                    )
                gnu_styles[name] = style
                print(
                    f"{gnu_label}: {name} SGR={style!r} "
                    f"{placement_key}={placed!r}"
                )

            sushline_label = f"Sushline (colored stats; {label_prefix} {colors})"
            sushline_stdout = measure(
                sushline_label, harness, case,
                {**color_env, "LS_COLORS": colors},
            )
            check_or_collect(
                check_sushline_colored_listing,
                sushline_stdout, directory_names, marker, sushline_label,
                expected_styles=None if collect_mismatches else gnu_styles,
                expected_unmarked=file_names,
            )
            for name in directory_names + file_names:
                style = filename_sgr_style(sushline_stdout, name)
                placed = filename_marker_follows_reset(sushline_stdout, name, marker)
                require_or_collect(
                    style == gnu_styles[name],
                    f"{sushline_label}: {name} SGR {style!r} differs from GNU {gnu_styles[name]!r}",
                )
                require_or_collect(
                    placed == (name in directory_names),
                    f"{sushline_label}: unexpected {placement_desc} placement for {name}",
                )
                if name in file_names:
                    require_or_collect(
                        style == "32",
                        f"{sushline_label}: {name} SGR {style!r} did not match '32'",
                    )
                print(
                    f"{sushline_label}: {name} SGR={style!r} "
                    f"{placement_key}={placed!r}"
                )

        # Measure direct executable mode classes with reset-valued `sg`/`su`
        # and suffix/marker controls using the paired pinned oracle fixture.
        mode_reset_case = root / "mode-class-reset-colors"
        mode_reset_case.mkdir()
        mode_reset_fixtures = (
            ("match-plain.txt", 0o755),
            ("match-setuid.txt", 0o4755),
            ("match-setgid.txt", 0o2755),
            ("match-both.txt", 0o6755),
        )
        for name, mode in mode_reset_fixtures:
            (mode_reset_case / name).touch()
            (mode_reset_case / name).chmod(mode)
        (mode_reset_case / "match-file.txt").touch()
        (mode_reset_case / "match-file.txt").chmod(0o644)
        for name, mode in mode_reset_fixtures + (("match-file.txt", 0o644),):
            require(
                stat.S_IMODE((mode_reset_case / name).stat().st_mode) == mode,
                f"mode reset fixture {name} does not carry mode {mode:04o}",
            )
        mode_reset_names = tuple(name for name, _ in mode_reset_fixtures)
        mode_reset_files = ("match-file.txt",)
        for colors, label in (
            ("ex=35:sg=0:su=00:*.txt=32", "sg=0 su=00"),
            ("ex=35:sg=00:su=00:*.txt=32", "sg=00 su=00"),
            ("ex=35:sg=:su=:*.txt=32", "empty sg/su controls"),
            ("ex=35:sg=31:su=33:*.txt=32", "active sg/su controls"),
        ):
            measure_directory_color_case(
                mode_reset_case, mode_reset_names, mode_reset_files,
                colors, f"direct executable mode reset {label}",
                collect_mismatches=True, marker="*",
            )

        # A compound suffix with an overlapping shorter suffix probes both
        # directory-mode precedence and last-match ordering beyond `.txt`.
        compound_suffix_case = root / "compound-directory-suffix"
        compound_suffix_case.mkdir()
        compound_directory_modes = (
            ("match-plain.tar.gz", 0o755),
            ("match-tw.tar.gz", 0o1777),
            ("match-ow.tar.gz", 0o0777),
            ("match-st.tar.gz", 0o1700),
        )
        for name, mode in compound_directory_modes:
            (compound_suffix_case / name).mkdir()
            (compound_suffix_case / name).chmod(mode)
        compound_suffix_file = compound_suffix_case / "match-file.tar.gz"
        compound_suffix_file.touch()
        compound_suffix_file.chmod(0o644)
        for name, mode in compound_directory_modes + (("match-file.tar.gz", 0o644),):
            require(
                stat.S_IMODE((compound_suffix_case / name).stat().st_mode) == mode,
                f"compound suffix fixture {name} does not carry mode {mode:04o}",
            )
        compound_suffix_dirs = tuple(name for name, _ in compound_directory_modes)
        compound_suffix_files = ("match-file.tar.gz",)
        compound_suffix_colors = (
            "di=36:tw=30:ow=33:st=35:*.tar.gz=31:*.gz=32:fi=34"
        )
        compound_suffix_styles = {
            "match-plain.tar.gz": "36",
            "match-tw.tar.gz": "30",
            "match-ow.tar.gz": "33",
            "match-st.tar.gz": "35",
            "match-file.tar.gz": "32",
        }
        measure_directory_color_case(
            compound_suffix_case, compound_suffix_dirs, compound_suffix_files,
            compound_suffix_colors, "compound directory suffix",
            expected_styles=compound_suffix_styles,
        )

        for colors, expected_styles in ow_st_suffix_styles.items():
            measure_directory_color_case(
                ow_st_suffix_case, ow_st_suffix_dirs, ow_st_suffix_files,
                colors, "ow/st directory suffix", expected_styles=expected_styles,
            )

        # Derive reset-valued class styles from pinned GNU rather than assuming
        # whether p6 treats them as active or falls back to another class.
        reset_ow_st_colors = (
            "di=36:ow=0:st=35:*.txt=32",
            "di=36:ow=33:st=00:*.txt=32",
            "di=36:ow=0:st=00:*.txt=32",
            "*.txt=32:ow=0:st=00",
        )
        for colors in reset_ow_st_colors:
            measure_directory_color_case(
                ow_st_suffix_case, ow_st_suffix_dirs, ow_st_suffix_files,
                colors, "ow/st reset values", collect_mismatches=True,
            )

        # Pinned GNU 8.3 p6 uses the built-in directory style when empty
        # `ow`/`st` entries have no `di`, ahead of a matching suffix.
        for colors, expected_styles in (
            (
                "ow=:st=:*.txt=32",
                {
                    "match-plain.txt": "01;34",
                    "match-ow.txt": "01;34",
                    "match-st.txt": "01;34",
                    "match-file.txt": "32",
                },
            ),
        ):
            measure_directory_color_case(
                empty_ow_st_suffix_case, empty_ow_st_suffix_dirs,
                empty_ow_st_suffix_files, colors,
                "ow/st empty values without di", expected_styles=expected_styles,
            )

        # Measured reset-valued `tw` directory fallback against a `.txt`
        # suffix and a regular-file control. Derive the pinned GNU SGR styles
        # rather than assuming whether p6 treats reset `tw` as active or falls
        # back to another class; collect mismatches so a known ow/st
        # difference cannot hide tw evidence.
        tw_suffix_case = root / "tw-directory-suffix"
        tw_suffix_case.mkdir()
        for name, mode in (
            ("match-tw.txt", 0o1777),
            ("match-ow.txt", 0o777),
            ("match-st.txt", 0o1700),
        ):
            (tw_suffix_case / name).mkdir()
            (tw_suffix_case / name).chmod(mode)
        tw_suffix_file = tw_suffix_case / "match-file.txt"
        tw_suffix_file.touch()
        tw_suffix_file.chmod(0o644)
        for name, mode in (
            ("match-tw.txt", 0o1777),
            ("match-ow.txt", 0o777),
            ("match-st.txt", 0o1700),
            ("match-file.txt", 0o644),
        ):
            require(
                stat.S_IMODE((tw_suffix_case / name).stat().st_mode) == mode,
                f"tw suffix fixture {name} does not carry mode {mode:04o}",
            )
        tw_suffix_dirs = ("match-tw.txt", "match-ow.txt", "match-st.txt")
        tw_suffix_files = ("match-file.txt",)
        reset_tw_colors = (
            "di=36:tw=0:ow=33:st=35:*.txt=32",
            "di=36:tw=00:ow=:st=35:*.txt=32",
            "di=36:tw=0:ow=00:st=00:*.txt=32",
            "*.txt=32:tw=0:ow=00:st=00",
        )
        for colors in reset_tw_colors:
            measure_directory_color_case(
                tw_suffix_case, tw_suffix_dirs, tw_suffix_files,
                colors, "tw reset values", collect_mismatches=True,
            )

        # Bounded ln=target oracle for reset-valued tw/ow/st directory targets
        # behind visible `.txt` symlink names. Derive per-link styles from
        # pinned GNU and collect mismatches so CI retains complete evidence.
        ln_tw_suffix_case = root / "ln-target-tw-reset-suffix"
        ln_tw_suffix_case.mkdir()
        for name, mode in (
            ("target-tw", 0o1777),
            ("target-ow", 0o0777),
            ("target-st", 0o1700),
        ):
            target = ln_tw_suffix_case / name
            target.mkdir()
            target.chmod(mode)
        ln_tw_suffix_targets = {
            "match-tw.txt": "target-tw",
            "match-ow.txt": "target-ow",
            "match-st.txt": "target-st",
        }
        for name, target in ln_tw_suffix_targets.items():
            (ln_tw_suffix_case / name).symlink_to(target)
        for name, mode in (
            ("target-tw", 0o1777),
            ("target-ow", 0o0777),
            ("target-st", 0o1700),
        ):
            require(
                stat.S_IMODE((ln_tw_suffix_case / name).stat().st_mode) == mode,
                f"ln=target tw suffix fixture {name} does not carry mode {mode:04o}",
            )
        ln_tw_suffix_names = tuple(ln_tw_suffix_targets)
        ln_tw_reset_colors = (
            "ln=target:di=36:tw=0:ow=33:st=35:*.txt=32",
            "ln=target:di=36:tw=00:ow=:st=35:*.txt=32",
            "ln=target:di=36:tw=0:ow=00:st=00:*.txt=32",
            "ln=target:*.txt=32:tw=0:ow=00:st=00",
            # Absent-class maps derive their styles from pinned GNU.
            "ln=target:di=36:*.txt=32",
            "ln=target:*.txt=32",
        )
        for colors in ln_tw_reset_colors:
            measure_directory_color_case(
                ln_tw_suffix_case, ln_tw_suffix_names, (),
                colors, "ln=target tw reset values", marker="@",
                collect_mismatches=True,
            )

        if matrix_errors:
            raise SystemExit("\n".join(matrix_errors))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"Usage: {sys.argv[0]} <sushline-harness>")
    run(Path(sys.argv[1]).resolve(strict=True))
