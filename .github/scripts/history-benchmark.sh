#!/usr/bin/env bash
# Opt-in history load benchmark against the pinned GNU Readline 8.3-p6 release.
#
# Dispatch-only workflow `history-benchmark` runs this script after installing
# the pinned release with install-readline-oracle.sh. The script builds the
# workspace-locked `history-load-bench` example around History::read_file and
# a small GNU C probe around read_history from the verified installed library,
# generates deterministic plain and #-timestamped single-line histories at
# 10k/100k/500k entries incrementally, compares all command and timestamp bytes
# between the two loaders via streaming temporary files before timing, then
# collects five fresh-process load-only wall-time and peak-RSS samples per case
# and implementation into a bounded machine-readable JSON report with raw
# samples and medians. Each probe times only the load call itself with a
# monotonic clock and reports Linux peak RSS from /proc/self/status VmHWM;
# this is per exec'd process image, unlike getrusage ru_maxrss inherited from
# a high-water parent. Startup happens before the clock and the semantic dump
# after it, so neither is included in reported time. The Rust dump streams
# entries without building one large string. The GNU probe selects
# `#` for timestamped files to match Sushline default.
set -euo pipefail
ulimit -c 0
report=/tmp/history_benchmark.json
rm -f -- "$report"
readline="$HOME/.cache/sushline/readline-oracle"
configure_flags=(--prefix="$readline" "${READLINE_ORACLE_CONFIGURE_FLAGS:-}")
source_identity="8.3-p6 fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc 21f0a03106dbe697337cd25c70eb0edbaa2bdb6d595b45f83285cdd35bac84de e27364396ba9f6debf7cbaaf1a669e2b2854241ae07f7eca74ca8a8ba0c97472 72dee13601ce38f6746eb15239999a7c56f8e1ff5eb1ec8153a1f213e4acdb29 1f189c4566aa35950964647b9ec3be1a821e42b86048129c63eb7f9d4d2f5a74 5481adbe161c9f6ba972c74db9e18c7aa351d3df3035cc4a673a1aa06247d1c6 4ebd261a608287796e171af0ea9af5a1e3122e46672accda2484b6698c47c1a4"
if [ "${READLINE_ORACLE_VERSION:-}" != 8.3 ] || \
  [ "${READLINE_ORACLE_PATCHLEVEL:-}" != 6 ] || \
  [ "${READLINE_ORACLE_SHA256:-}" != fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc ] || \
  [ "${READLINE_ORACLE_CONFIGURE_FLAGS:-}" != "--with-shared-termcap-library" ] || \
  [ ! -f "$readline/lib/libreadline.so" ] || \
  [ ! -f "$readline/lib/libhistory.so" ] || \
  [ "$(cat "$readline/build-source" 2>/dev/null)" != "$source_identity" ] || \
  [ "$(cat "$readline/build-configuration" 2>/dev/null)" != "configure-accepted-v1 ${configure_flags[*]}" ]; then
  echo 'history benchmark requires the exact pinned Readline 8.3-p6 cache' >&2
  exit 1
fi
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work=$(mktemp -d /tmp/sushline-history-benchmark-XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cat > "$work/gnu-probe.c" <<'PROBE'
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <readline/readline.h>
#include <readline/history.h>

static long long now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000000000LL + ts.tv_nsec;
}

static void print_hex(const char *s) {
    for (const unsigned char *p = (const unsigned char *)s; *p; p++)
        printf("%02x", (unsigned int)*p);
}

int main(int argc, char **argv) {
    if (argc != 4 ||
        (strcmp(argv[2], "plain") != 0 && strcmp(argv[2], "timestamped") != 0) ||
        (strcmp(argv[3], "dump") != 0 && strcmp(argv[3], "time") != 0))
        return 2;
    if (RL_READLINE_VERSION != 0x0803 || rl_readline_version != 0x0803)
        return 2;
    using_history();
    /* Set the marker only for timestamped fixtures, matching Sushline's
       default parser without an untimed file open. */
    if (strcmp(argv[2], "timestamped") == 0)
        history_comment_char = '#';
    long long start = now_ns();
    int status = read_history(argv[1]);
    long long stop = now_ns();
    if (status != 0) {
        fprintf(stderr, "read_history status=%d\n", status);
        return 1;
    }
    FILE *status_file = fopen("/proc/self/status", "r");
    if (!status_file) {
        perror("open /proc/self/status");
        return 5;
    }
    char status_line[256];
    long rss = -1;
    while (fgets(status_line, sizeof(status_line), status_file)) {
        if (strncmp(status_line, "VmHWM:", 6) == 0) {
            if (sscanf(status_line + 6, "%ld", &rss) != 1 || rss < 0)
                rss = -1;
            break;
        }
    }
    fclose(status_file);
    if (rss < 0) {
        fprintf(stderr, "missing or invalid VmHWM in /proc/self/status\n");
        return 5;
    }
    int count = history_length;
    if (strcmp(argv[3], "time") == 0) {
        printf("entries=%d load_ns=%lld maxrss_kb=%ld\n", count, stop - start, rss);
        clear_history();
        return 0;
    }
    HIST_ENTRY **list = history_list();
    fprintf(stderr, "entries=%d load_ns=%lld maxrss_kb=%ld\n", count, stop - start, rss);
    for (int i = 0; i < count; i++) {
        if (!list || !list[i] || !list[i]->line)
            return 3;
        const char *line = list[i]->line;
        const char *stamped = (list[i]->timestamp != NULL) ? list[i]->timestamp : "";
        printf("entry[%d] line_bytes=%zu line_hex=", i, strlen(line));
        print_hex(line);
        if (stamped[0] == '\0') {
            printf(" timestamp_present=0 timestamp_hex=-\n");
        } else {
            printf(" timestamp_present=1 timestamp_hex=");
            print_hex(stamped);
            printf("\n");
        }
    }
    clear_history();
    return 0;
}
PROBE
timeout 120 cc -Wall -Wextra -Werror -O2 -o "$work/gnu-probe" "$work/gnu-probe.c" \
  -I"$readline/include" -L"$readline/lib" -Wl,--no-as-needed \
  -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" -lhistory -lreadline
loader_report=$(env -u SHELLOPTS timeout 5 ldd "$work/gnu-probe")
loaded=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [ -z "$loaded" ] || printf '%s\n' "$loaded" | grep -v -F "=> $readline/lib/" || \
  ! printf '%s\n' "$loaded" | grep -q libreadline || \
  ! printf '%s\n' "$loaded" | grep -q libhistory; then
  echo 'history benchmark probe did not load both pinned libraries' >&2
  exit 1
fi
(cd "$repo" && timeout 600 cargo build --locked --release -p sushline-history --example history-load-bench)
rust_probe="$repo/target/release/examples/history-load-bench"
test -x "$rust_probe"
python3 - "$work/gnu-probe" "$rust_probe" "$work" "$report" "$readline" <<'PYPROBE'
import hashlib
import json
import os
import platform
import re
import subprocess
import sys

gnu_probe, rust_probe, work, report, readline = sys.argv[1:6]
sizes = (10000, 100000, 500000)
kinds = ("plain", "timestamped")
samples = 5
fixture_dir = os.path.join(work, "fixtures")
os.makedirs(fixture_dir, exist_ok=True)
line_re = re.compile(r"^entries=(\d+) load_ns=(\d+) maxrss_kb=(\d+)$")


def median(values):
    ordered = sorted(values)
    count = len(ordered)
    middle = count // 2
    if count % 2 == 1:
        return ordered[middle]
    return (ordered[middle - 1] + ordered[middle]) // 2


def write_fixture(kind, count, path):
    digest = hashlib.sha256()
    total = 0
    with open(path, "wb") as handle:
        chunk = []

        def flush():
            nonlocal total
            data = "".join(chunk).encode("ascii")
            handle.write(data)
            digest.update(data)
            total += len(data)
            chunk.clear()

        if kind == "plain":
            for i in range(count):
                chunk.append("benchmark-command-%06d\n" % i)
                if len(chunk) >= 2000:
                    flush()
        else:
            base = 1700000000
            for i in range(count):
                chunk.append("#%d\nbenchmark-command-%06d\n" % (base + i, i))
                if len(chunk) >= 1000:
                    flush()
        if chunk:
            flush()
    return total, digest.hexdigest()


def run_time_probe(probe, fixture, kind):
    proc = subprocess.run(
        ["timeout", "120", probe, fixture, kind, "time"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
        timeout=150,
    )
    if proc.returncode != 0:
        sys.stderr.write("%s time failed: %d\n%s\n" % (
            probe, proc.returncode, proc.stderr.decode("utf8", "replace")[:2000]))
        sys.exit(1)
    return proc


def run_dump_to_file(probe, fixture, kind, out_path):
    with open(out_path, "wb") as out:
        proc = subprocess.run(
            ["timeout", "120", probe, fixture, kind, "dump"],
            stdout=out,
            stderr=subprocess.PIPE,
            env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
            timeout=150,
        )
    if proc.returncode != 0:
        sys.stderr.write("%s dump failed: %d\n%s\n" % (
            probe, proc.returncode, proc.stderr.decode("utf8", "replace")[:2000]))
        sys.exit(1)
    return proc.stderr


def timing_line(output):
    text = output.decode("ascii").strip().splitlines()
    if len(text) != 1:
        sys.stderr.write("expected one timing line, got %d\n" % len(text))
        sys.exit(1)
    match = line_re.fullmatch(text[0].strip())
    if match is None:
        sys.stderr.write("unparseable timing line: %r\n" % text[0][:200])
        sys.exit(1)
    return int(match.group(1)), int(match.group(2)), int(match.group(3))


def hash_and_compare(gnu_path, rust_path, name):
    gnu_size = os.path.getsize(gnu_path)
    rust_size = os.path.getsize(rust_path)
    digest = hashlib.sha256()
    with open(gnu_path, "rb") as left, open(rust_path, "rb") as right:
        while True:
            left_chunk = left.read(1048576)
            right_chunk = right.read(1048576)
            if left_chunk != right_chunk:
                sys.stderr.write("dump mismatch for %s: gnu=%d rust=%d bytes\n" % (
                    name, gnu_size, rust_size))
                with open(gnu_path, "rb") as gnu_lines, open(rust_path, "rb") as rust_lines:
                    for index, (left_line, right_line) in enumerate(zip(gnu_lines, rust_lines)):
                        if left_line != right_line:
                            sys.stderr.write("first difference at entry %d\n" % index)
                            sys.stderr.write("gnu: %s\n" % left_line[:300].decode("ascii", "replace"))
                            sys.stderr.write("rust: %s\n" % right_line[:300].decode("ascii", "replace"))
                            break
                    else:
                        sys.stderr.write("dump lengths differ without a line difference\n")
                sys.exit(1)
            if not left_chunk:
                break
            digest.update(left_chunk)
    return digest.hexdigest()


cases = []
gnu_dump = os.path.join(work, "gnu.dump")
rust_dump = os.path.join(work, "rust.dump")
for kind in kinds:
    for count in sizes:
        name = "%s-%d" % (kind, count)
        fixture = os.path.join(fixture_dir, "history-%s" % name)
        fixture_len, digest = write_fixture(kind, count, fixture)
        gnu_stderr = run_dump_to_file(gnu_probe, fixture, kind, gnu_dump)
        rust_stderr = run_dump_to_file(rust_probe, fixture, kind, rust_dump)
        gnu_entries, _, _ = timing_line(gnu_stderr)
        rust_entries, _, _ = timing_line(rust_stderr)
        if gnu_entries != count or rust_entries != count:
            sys.stderr.write("entry count mismatch for %s: gnu=%d rust=%d\n" % (
                name, gnu_entries, rust_entries))
            sys.exit(1)
        dump_digest = hash_and_compare(gnu_dump, rust_dump, name)
        gnu_ns, gnu_rss, rust_ns, rust_rss = [], [], [], []
        implementations = [
            ("gnu", gnu_probe, gnu_ns, gnu_rss),
            ("sushline", rust_probe, rust_ns, rust_rss),
        ]
        for sample in range(samples):
            order = implementations if sample % 2 == 0 else reversed(implementations)
            for label, probe, times, rss_values in order:
                entries, load_ns, maxrss = timing_line(run_time_probe(
                    probe, fixture, kind).stdout)
                if entries != count or load_ns <= 0 or maxrss <= 0:
                    sys.stderr.write("invalid %s timing sample for %s\n" % (label, name))
                    sys.exit(1)
                times.append(load_ns)
                rss_values.append(maxrss)
        cases.append({
            "fixture": kind,
            "entries": count,
            "fixture_bytes": fixture_len,
            "fixture_sha256": digest,
            "dump_sha256": dump_digest,
            "agreement": "ok",
            "sushline": {"load_ns": rust_ns, "maxrss_kb": rust_rss,
                         "load_ns_median": median(rust_ns),
                         "maxrss_kb_median": median(rust_rss)},
            "gnu": {"load_ns": gnu_ns, "maxrss_kb": gnu_rss,
                    "load_ns_median": median(gnu_ns),
                    "maxrss_kb_median": median(gnu_rss)},
        })
        print("case %s agreement ok bytes=%d dump=%s" % (name, fixture_len, dump_digest[:16]),
              flush=True)


def command_text(argv):
    try:
        proc = subprocess.run(argv, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, timeout=30)
        text = proc.stdout.decode("utf8", "replace").strip().splitlines()
        return text[0][:200] if text else "unknown"
    except Exception:
        return "unknown"


payload = {
    "benchmark": "history-load",
    "pinned": {
        "readline_version": os.environ.get("READLINE_ORACLE_VERSION", "8.3"),
        "readline_patchlevel": os.environ.get("READLINE_ORACLE_PATCHLEVEL", "6"),
        "readline_base_sha256": os.environ.get(
            "READLINE_ORACLE_SHA256",
            "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc"),
        "readline_configure_flags": os.environ.get(
            "READLINE_ORACLE_CONFIGURE_FLAGS", "--with-shared-termcap-library"),
        "readline_patch_sha256": [
            "21f0a03106dbe697337cd25c70eb0edbaa2bdb6d595b45f83285cdd35bac84de",
            "e27364396ba9f6debf7cbaaf1a669e2b2854241ae07f7eca74ca8a8ba0c97472",
            "72dee13601ce38f6746eb15239999a7c56f8e1ff5eb1ec8153a1f213e4acdb29",
            "1f189c4566aa35950964647b9ec3be1a821e42b86048129c63eb7f9d4d2f5a74",
            "5481adbe161c9f6ba972c74db9e18c7aa351d3df3035cc4a673a1aa06247d1c6",
            "4ebd261a608287796e171af0ea9af5a1e3122e46672accda2484b6698c47c1a4",
        ],
        "readline_runtime": "8.3",
        "readline_header": "0x0803",
        "sushline_loader": "History::read_file",
        "gnu_loader": "read_history",
    },
    "environment": {
        "uname": platform.uname()._asdict(),
        "rustc": command_text(["rustc", "--version"]),
        "cargo": command_text(["cargo", "--version"]),
        "cc": command_text(["cc", "--version"]),
    },
    "method": {
        "fixtures": "deterministic single-line plain and #-timestamped histories written incrementally",
        "sizes": list(sizes),
        "samples_per_case": samples,
        "timing": "in-process monotonic load-only wall time around "
                  "read_history/History::read_file; startup and dump excluded",
        "memory": "Linux process peak RSS from /proc/self/status VmHWM after load, before dump; VmHWM resets for the exec'd image instead of inheriting parent high-water RSS",
        "page_cache": "warm: semantic comparison reads each fixture before timing",
        "agreement": "all command and timestamp bytes compared via streaming files before timing",
    },
    "cases": cases,
}
with open(report, "w", encoding="utf8") as handle:
    json.dump(payload, handle, indent=2, sort_keys=True)
    handle.write("\n")
size = os.path.getsize(report)
print("report=%s bytes=%d cases=%d" % (report, size, len(cases)), flush=True)
if size > 65536:
    sys.stderr.write("benchmark report exceeded its size bound\n")
    sys.exit(1)
PYPROBE
test -f "$report"
echo "history benchmark report: $report"
