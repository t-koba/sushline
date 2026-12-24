#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0
readline="$HOME/.cache/sushline/readline-oracle"
trap 'rm -f /tmp/readline_named_include_probe{,.c} /tmp/readline_empty_home{.c,.so}' EXIT
# Measurement-only direct-library probe for named-user and
# nonexistent-user `$include` behavior. The C program initializes
# the pinned library with no user configuration, then reads one
# test-owned outer file that includes a test-owned file through a
# `~user/` spelling, includes a controlled missing-user path, and
# sets a mode after that include to expose whether parsing continued.
# The report retains only release, status and state booleans,
# diagnostic presence, and cleanup fields. This is a direct-library
# measurement against the pinned release only; it makes no Bash-behavior or
# public-C-ABI claim and leaves recursive-include cycle handling
# out of scope. A separate synthetic empty-home account trial below
# uses a test-only interposer; it does not share the unknown-user case.
cat > /tmp/readline_named_include_probe.c <<'PROBE'
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <readline/readline.h>

extern int rl_readline_version;

int main(int argc, char **argv) {
    if (argc != 2) {
        return 2;
    }
    printf("readline_release=%d.%d\n", rl_readline_version >> 8,
           rl_readline_version & 0xff);
    fflush(stdout);
    if (rl_initialize() != 0) {
        return 1;
    }
    int status = rl_read_init_file(argv[1]);
    printf("read_status=%d\n", status);
    const char *value = rl_variable_value("completion-ignore-case");
    int is_on = value != NULL && strcmp(value, "on") == 0;
    const char *mode = rl_variable_value("editing-mode");
    int is_vi = mode != NULL && strncmp(mode, "vi", 2) == 0;
    printf("completion_ignore_case_on=%d\n", is_on);
    printf("editing_mode_vi=%d\n", is_vi);
    unsigned int (*hits)(void) = dlsym(RTLD_DEFAULT, "sushline_empty_home_hits");
    if (hits != NULL) {
        printf("interposer_hits=%u\n", hits());
    }
    fflush(stdout);
    return 0;
}
PROBE
cc -Wall -Wextra -Werror -o /tmp/readline_named_include_probe \
  /tmp/readline_named_include_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,-rpath,"$readline/lib" -lreadline -ldl 2>/dev/null
# The probe has to load the pinned release, not the image's
# library, or the measurement repeats an observation made elsewhere.
loader_report=$(env -u SHELLOPTS ldd /tmp/readline_named_include_probe 2>/dev/null)
readline_libraries=$(printf '%s\n' "$loader_report" | grep 'libreadline' || true)
if [ -z "$readline_libraries" ]; then
  echo "the named-include probe loaded no Readline library" >&2
  exit 1
fi
if printf '%s\n' "$readline_libraries" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the named-include probe loaded Readline outside the pinned prefix" >&2
  exit 1
fi
# Only the fixed synthetic name is intercepted. All other account
# lookups delegate to libc; neither host passwd data nor HOME changes.
cat > /tmp/readline_empty_home.c <<'INTERPOSER'
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <pwd.h>
#include <stddef.h>
#include <string.h>

#define TEST_USER "sushline-empty-home-inputrc"
static unsigned int hits;
static const char data[] = TEST_USER "\0x\0\0\0/bin/false";

unsigned int sushline_empty_home_hits(void) { return hits; }

static int fill(struct passwd *entry, char *buffer, size_t length) {
    if (length < sizeof(data)) {
        return ERANGE;
    }
    memcpy(buffer, data, sizeof(data));
    *entry = (struct passwd) {
        .pw_name = buffer,
        .pw_passwd = buffer + sizeof(TEST_USER),
        .pw_uid = 12345,
        .pw_gid = 12345,
        .pw_gecos = buffer + sizeof(TEST_USER) + 2,
        .pw_dir = buffer + sizeof(TEST_USER) + 3,
        .pw_shell = buffer + sizeof(TEST_USER) + 4,
    };
    return 0;
}

struct passwd *getpwnam(const char *name) {
    if (strcmp(name, TEST_USER) == 0) {
        static struct passwd entry;
        static char buffer[sizeof(data)];
        ++hits;
        fill(&entry, buffer, sizeof(buffer));
        return &entry;
    }
    struct passwd *(*next)(const char *) = dlsym(RTLD_NEXT, "getpwnam");
    if (next == NULL) {
        errno = ENOSYS;
        return NULL;
    }
    return next(name);
}

int getpwnam_r(const char *name, struct passwd *entry, char *buffer,
              size_t length, struct passwd **result) {
    if (strcmp(name, TEST_USER) == 0) {
        ++hits;
        int status = fill(entry, buffer, length);
        *result = status == 0 ? entry : NULL;
        return status;
    }
    int (*next)(const char *, struct passwd *, char *, size_t,
                struct passwd **) = dlsym(RTLD_NEXT, "getpwnam_r");
    if (next == NULL) {
        *result = NULL;
        return ENOSYS;
    }
    return next(name, entry, buffer, length, result);
}
INTERPOSER
if ! cc -Wall -Wextra -Werror -shared -fPIC -o /tmp/readline_empty_home.so \
  /tmp/readline_empty_home.c -ldl 2>/dev/null; then
  echo "empty-home interposer compilation failed" >&2
  exit 1
fi
# The fixture owns every input file it reads: for each of two
# trials, one included file under a fresh uniquely named directory
# in the current account's passwd home, and one outer file in
# temporary storage that includes it through `~user/`, then attempts
# a controlled nonexistent-user include before a later mode setting.
# Reports omit both account names and paths. Each trial runs the
# probe in a separate subprocess with a 5-second timeout; temporary
# files are removed in `finally`.
python3 - <<'PYPROBE' | tee /tmp/readline_named_include.out
import os
import pwd
import re
import resource
import shutil
import subprocess
import tempfile

# Each trial emits release/status fields, the known-user include
# result, the post-missing-include mode result, a sanitized stderr
# presence bit, and probe/cleanup status. Only these bounded fields
# are reported; raw diagnostics, account names, and paths are not.
probe = "/tmp/readline_named_include_probe"
expected = os.environ["READLINE_ORACLE_VERSION"]
resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
account = pwd.getpwuid(os.getuid())
username = account.pw_name
home = account.pw_dir
unknown_user = "sushline-no-such-inputrc-user-20261026"
try:
    pwd.getpwnam(unknown_user)
except KeyError:
    pass
else:
    raise SystemExit("the controlled nonexistent-account fixture is unavailable")

def run_trial(label):
    tempdir = tempfile.mkdtemp(prefix="sushline-named-include-", dir=home)
    outer_path = None
    timed_out = False
    record = {}
    try:
        relative = os.path.relpath(tempdir, home)
        included_path = os.path.join(tempdir, "included.inputrc")
        with open(included_path, "w", encoding="utf-8") as handle:
            handle.write("set completion-ignore-case on\n")
        descriptor, outer_path = tempfile.mkstemp(
            prefix="sushline-named-include-outer-", suffix=".inputrc"
        )
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            handle.write(f'$include ~{username}/{relative}/included.inputrc\n')
            handle.write("set editing-mode emacs\n")
            handle.write(f'$include ~{unknown_user}/missing.inputrc\n')
            handle.write("set editing-mode vi\n")
        env = os.environ.copy()
        env["INPUTRC"] = "/dev/null"
        env["LC_ALL"] = "C"
        env["TERM"] = "dumb"
        try:
            completed = subprocess.run(
                [probe, outer_path],
                input=b"",
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                env=env,
                timeout=5,
            )
        except subprocess.TimeoutExpired:
            timed_out = True
            print(f"{label}_probe_timeout=1")
            print(f"{label}_fixture_completed=0")
            record["timeout"] = True
            record["completed"] = False
        else:
            text = completed.stdout.decode("utf-8", "replace")
            fields = {}
            for line in text.splitlines():
                key, separator, value = line.partition("=")
                if separator and key in {
                    "readline_release",
                    "read_status",
                    "completion_ignore_case_on",
                    "editing_mode_vi",
                }:
                    fields[key] = value
            required = {
                "readline_release",
                "read_status",
                "completion_ignore_case_on",
                "editing_mode_vi",
            }
            if fields.keys() != required:
                raise SystemExit(f"direct-library measurement {label} omitted a result field")
            expected_fields = {
                "read_status": "0",
                "completion_ignore_case_on": "1",
                "editing_mode_vi": "1",
            }
            if any(fields[key] != value for key, value in expected_fields.items()):
                raise SystemExit(f"direct-library measurement {label} differed from the pinned outcome")
            if fields["readline_release"] != expected:
                raise SystemExit(f"direct-library measurement {label} used an unexpected release")
            print(f"{label}_readline_release={fields['readline_release']}")
            print(f"{label}_read_status={fields['read_status']}")
            print(f"{label}_completion_ignore_case_on={fields['completion_ignore_case_on']}")
            print(f"{label}_editing_mode_vi={fields['editing_mode_vi']}")
            stderr_nonempty = bool(completed.stderr)
            if stderr_nonempty:
                raise SystemExit(f"direct-library measurement {label} emitted unexpected stderr")
            print(f"{label}_probe_stderr_nonempty={int(stderr_nonempty)}")
            print(f"{label}_probe_timeout=0")
            print(f"{label}_probe_returncode={completed.returncode}")
            print(f"{label}_fixture_completed={int(completed.returncode == 0)}")
            record.update(fields)
            record["returncode"] = completed.returncode
            record["stderr_nonempty"] = stderr_nonempty
            record["timeout"] = False
            record["completed"] = completed.returncode == 0
            if completed.returncode != 0:
                raise SystemExit(f"direct-library probe {label} exited unsuccessfully")
    finally:
        tempdir_removed = False
        try:
            shutil.rmtree(tempdir, ignore_errors=True)
            tempdir_removed = not os.path.exists(tempdir)
        except Exception:
            tempdir_removed = False
        outer_removed = True
        if outer_path is not None:
            try:
                os.unlink(outer_path)
            except FileNotFoundError:
                pass
            except OSError:
                outer_removed = False
            else:
                outer_removed = True
        print(f"{label}_tempdir_cleanup={int(tempdir_removed)}")
        print(f"{label}_outer_cleanup={int(outer_removed)}")
        record["tempdir_cleanup"] = tempdir_removed
        record["outer_cleanup"] = outer_removed
    if timed_out:
        raise SystemExit(f"direct-library measurement {label} timed out")
    if not tempdir_removed or not outer_removed:
        raise SystemExit(f"direct-library measurement {label} cleanup failed")
    return record

first = run_trial("trial1")
second = run_trial("trial2")
for key in (
    "readline_release",
    "read_status",
    "completion_ignore_case_on",
    "editing_mode_vi",
    "stderr_nonempty",
    "returncode",
):
    if first[key] != second[key]:
        raise SystemExit("direct-library named-user trials disagree")

# One independent CWD-relative marker fixture. The account lookup must
# be hit, but no GNU outcome is presumed before pinned evidence arrives.
# Only validated bounded fields are printed, never child diagnostics.
def run_empty_home_trial():
    tempdir = tempfile.mkdtemp(prefix="sushline-empty-home-", dir="/tmp")
    try:
        marker = os.path.basename(tempdir) + ".inputrc"
        if os.path.exists("/" + marker):
            raise SystemExit("empty-home marker fixture is unavailable")
        with open(os.path.join(tempdir, marker), "w", encoding="utf-8") as handle:
            handle.write("set completion-ignore-case on\n")
        outer = os.path.join(tempdir, "outer.inputrc")
        with open(outer, "w", encoding="utf-8") as handle:
            handle.write("set completion-ignore-case off\nset editing-mode emacs\n")
            handle.write(f"$include ~sushline-empty-home-inputrc/{marker}\n")
            handle.write("set editing-mode vi\n")
        env = os.environ.copy()
        env.update(INPUTRC="/dev/null", LC_ALL="C", TERM="dumb",
                   LD_PRELOAD="/tmp/readline_empty_home.so")
        try:
            completed = subprocess.run(
                [probe, outer], input=b"", stdout=subprocess.PIPE,
                stderr=subprocess.PIPE, cwd=tempdir, env=env, timeout=5,
            )
        except subprocess.TimeoutExpired:
            raise SystemExit("empty-home probe timed out") from None
        if completed.returncode != 0:
            raise SystemExit("empty-home probe exited unsuccessfully")
        fields = dict(line.partition("=")[::2] for line in
                      completed.stdout.decode("ascii", "replace").splitlines())
        patterns = {
            "readline_release": re.escape(expected),
            "read_status": r"-?[0-9]{1,10}",
            "completion_ignore_case_on": r"[01]",
            "editing_mode_vi": r"[01]",
            "interposer_hits": r"[0-9]{1,5}",
        }
        if fields.keys() != patterns.keys() or any(
            re.fullmatch(pattern, fields[key]) is None
            for key, pattern in patterns.items()
        ):
            raise SystemExit("empty-home probe emitted invalid result fields")
        expected_fields = {
            "read_status": "0",
            "completion_ignore_case_on": "0",
            "editing_mode_vi": "1",
            "interposer_hits": "1",
        }
        if any(fields[key] != value for key, value in expected_fields.items()):
            raise SystemExit("empty-home result differed from the pinned outcome")
        if completed.stderr:
            raise SystemExit("empty-home probe emitted unexpected stderr")
        print("empty_home_pinned_loader_guard=1")
        print(f"empty_home_readline_release={fields['readline_release']}")
        print(f"empty_home_read_status={fields['read_status']}")
        print(f"empty_home_relative_marker_loaded={fields['completion_ignore_case_on']}")
        print(f"empty_home_editing_mode_vi={fields['editing_mode_vi']}")
        print(f"empty_home_stderr_nonempty={int(bool(completed.stderr))}")
        print(f"empty_home_interposer_hits={fields['interposer_hits']}")
    except OSError:
        raise SystemExit("empty-home fixture setup or execution failed") from None
    finally:
        shutil.rmtree(tempdir, ignore_errors=True)
        if os.path.exists(tempdir):
            raise SystemExit("empty-home fixture cleanup failed")

run_empty_home_trial()
PYPROBE
