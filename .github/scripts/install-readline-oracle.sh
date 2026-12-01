#!/usr/bin/env bash
set -euo pipefail
prefix="$HOME/.cache/sushline/readline-oracle"
# The configuration the build is configured with is part of the
# identity of the evidence, so it is recorded next to the library
# it built. A cached library that was built with another
# configuration is rebuilt, so the job never measures a build it
# did not configure.
marker="$prefix/build-configuration"
configure_flags=(--prefix="$prefix" "$READLINE_ORACLE_CONFIGURE_FLAGS")
# This identity prevents a cached build from before the configure
# acceptance check from being reused as if it had passed the check.
configure_identity="configure-accepted-v1 ${configure_flags[*]}"
recorded=""
if [ -f "$marker" ]; then
  recorded=$(cat "$marker")
fi
if [ ! -f "$prefix/lib/libreadline.so" ] || [ "$recorded" != "$configure_identity" ]; then
  # This build needs the terminal-capability headers and library. The
  # runner image ships without package lists, so the index is
  # refreshed before the install.
  sudo apt-get update
  sudo apt-get install -y libncurses-dev
  curl -fsSL \
    --connect-timeout 20 \
    --max-time 300 \
    --retry 5 \
    --retry-connrefused \
    --retry-delay 2 \
    --retry-max-time 240 \
    -o /tmp/readline-$READLINE_ORACLE_VERSION.tar.gz \
    https://ftp.gnu.org/gnu/readline/readline-$READLINE_ORACLE_VERSION.tar.gz
  echo "$READLINE_ORACLE_SHA256  /tmp/readline-$READLINE_ORACLE_VERSION.tar.gz" | sha256sum --check --strict
  tar -xzf /tmp/readline-$READLINE_ORACLE_VERSION.tar.gz -C /tmp
  cd /tmp/readline-$READLINE_ORACLE_VERSION
  # The prefix the job installs into, and the options the
  # configuration names. The configuration is part of the
  # evidence's identity, because the oracle compares redisplay
  # bytes, so the build is configured with the named options
  # instead of the release's defaults, and the library it comes
  # out with is checked after the build.
  # The configuration the job names is the configuration the
  # build is given, and a configure that does not recognize an
  # option reports it and carries on, so the configure's own
  # report is checked and a build that ignored an option stops
  # the job.
  ./configure "${configure_flags[@]}" 2>&1 | tee /tmp/readline_configure.log
  if grep -q 'unrecognized options' /tmp/readline_configure.log; then
    echo "the pinned Readline configure did not accept: ${configure_flags[*]}" >&2
    exit 1
  fi
  make -j"$(nproc)"
  make install
  # The configuration the library was built with is recorded, so
  # the next run knows which build it is looking at.
  printf '%s\n' "$configure_identity" > "$marker"
fi
echo "readline_configuration=${configure_flags[*]}"
echo "readline_configure_check=configure-accepted-v1"
# The release the compatibility document names is the release the
# library carries, so a build of another release cannot pass as
# the pinned one.
cat > /tmp/readline_release.c <<'PROBE'
#include <stdio.h>

extern int rl_readline_version;

int main(void) {
    printf("%d.%d\n", rl_readline_version >> 8, rl_readline_version & 0xff);
    return 0;
}
PROBE
cc -o /tmp/readline_release /tmp/readline_release.c \
  -L"$prefix/lib" -Wl,-rpath,"$prefix/lib" -lreadline
release=$(/tmp/readline_release)
echo "readline_release=$release"
test "$release" = "$READLINE_ORACLE_VERSION"
# The terminal library the built library was linked against is
# part of the evidence's identity, so the build is checked to
# link a terminal-capability library. A build that came out
# without one is named and stops the job. The release links
# whichever of them its own detection found, so the check accepts
# the family and the job log names the one that was linked.
#
# The loader is a shell script of its own, and the shell that runs
# this step exports the options it runs with, which makes that
# script fail on a variable it leaves unset, so the loader is
# asked without them.
loader_report=$(env -u SHELLOPTS ldd "$prefix/lib/libreadline.so")
echo "$loader_report"
if ! printf '%s\n' "$loader_report" | grep -E 'libtinfo|libncurses|libtermcap'; then
  echo "the pinned Readline build did not link a terminal-capability library" >&2
  exit 1
fi
