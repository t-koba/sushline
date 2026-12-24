#!/usr/bin/env bash
set -euo pipefail
readline="$HOME/.cache/sushline/readline-oracle"
# The claim the compatibility row makes is about the release the
# document targets, so the probe runs against the pinned release
# too and the claim is checked there, not only observed on the
# 8.2 release the runner image ships.
cc -o /tmp/readline_probe_pinned /tmp/readline_probe.c \
  -L"$readline/lib" -Wl,-rpath,"$readline/lib" -lreadline
echo "" | /tmp/readline_probe_pinned /tmp/readline_probe_pinned || true
cat /tmp/readline_probe_pinned.report
# The probe has to link the pinned release, not the image's
# library, or the check repeats the observation above.
env -u SHELLOPTS ldd /tmp/readline_probe_pinned | grep -F "$readline/lib/libreadline"
grep -qx "readline_release=$READLINE_ORACLE_VERSION" /tmp/readline_probe_pinned.report
grep -qx 'prompt_in_stdout=1' /tmp/readline_probe_pinned.report
