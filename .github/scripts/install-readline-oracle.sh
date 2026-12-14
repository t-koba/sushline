#!/usr/bin/env bash
set -euo pipefail
prefix="$HOME/.cache/sushline/readline-oracle"
# GNU's Readline 8.3 patch series, in order from readline83-001 to -006.
patch_sha256=(
  21f0a03106dbe697337cd25c70eb0edbaa2bdb6d595b45f83285cdd35bac84de
  e27364396ba9f6debf7cbaaf1a669e2b2854241ae07f7eca74ca8a8ba0c97472
  72dee13601ce38f6746eb15239999a7c56f8e1ff5eb1ec8153a1f213e4acdb29
  1f189c4566aa35950964647b9ec3be1a821e42b86048129c63eb7f9d4d2f5a74
  5481adbe161c9f6ba972c74db9e18c7aa351d3df3035cc4a673a1aa06247d1c6
  4ebd261a608287796e171af0ea9af5a1e3122e46672accda2484b6698c47c1a4
)
if [[ "$READLINE_ORACLE_VERSION" != 8.3 || "$READLINE_ORACLE_PATCHLEVEL" != "${#patch_sha256[@]}" ]]; then
  echo "no pinned patch series for Readline $READLINE_ORACLE_VERSION patch level $READLINE_ORACLE_PATCHLEVEL" >&2
  exit 1
fi

configure_flags=(--prefix="$prefix" "$READLINE_ORACLE_CONFIGURE_FLAGS")
configure_identity="configure-accepted-v1 ${configure_flags[*]}"
source_identity="$READLINE_ORACLE_VERSION-p$READLINE_ORACLE_PATCHLEVEL $READLINE_ORACLE_SHA256 ${patch_sha256[*]}"
configuration_marker="$prefix/build-configuration"
source_marker="$prefix/build-source"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

fetch_pinned() {
  local url=$1 digest=$2 file="$work/${1##*/}"
  curl -fsSL --proto '=https' --proto-redir '=https' \
    --connect-timeout 20 \
    --max-time 300 \
    --retry 5 \
    --retry-connrefused \
    --retry-delay 2 \
    --retry-max-time 240 \
    -o "$file" "$url"
  printf '%s  %s\n' "$digest" "$file" | sha256sum --check --strict
}

# The ABI release number cannot distinguish patch levels. A cache hit must
# carry the source and configuration identities recorded by a checked build.
if [ ! -f "$prefix/lib/libreadline.so" ] ||
   [ "$(cat "$configuration_marker" 2>/dev/null)" != "$configure_identity" ] ||
   [ "$(cat "$source_marker" 2>/dev/null)" != "$source_identity" ]; then
  rm -f "$source_marker"
  # The runner ships without package lists; refresh them before installing
  # the terminal-capability headers needed by the build. An unrelated
  # third-party repository that no longer answers must not fail the refresh:
  # the install below still requires the packages this build needs.
  sudo apt-get update || true
  sudo apt-get install -y libncurses-dev
  gnu=https://ftp.gnu.org/gnu/readline
  tarball="readline-$READLINE_ORACLE_VERSION.tar.gz"
  fetch_pinned "$gnu/$tarball" "$READLINE_ORACLE_SHA256"
  tar -xzf "$work/$tarball" -C "$work"
  cd "$work/readline-$READLINE_ORACLE_VERSION"
  for i in "${!patch_sha256[@]}"; do
    printf -v patch_name 'readline83-%03d' "$((i + 1))"
    fetch_pinned "$gnu/readline-$READLINE_ORACLE_VERSION-patches/$patch_name" "${patch_sha256[i]}"
    patch --batch --forward --fuzz=0 -p0 < "$work/$patch_name"
  done
  if [ "$(grep -Ev '^[[:space:]]*(#.*)?$' patchlevel)" != "$READLINE_ORACLE_PATCHLEVEL" ]; then
    echo "the patched Readline source must have patch level $READLINE_ORACLE_PATCHLEVEL" >&2
    exit 1
  fi
  # Configure can warn and continue after ignoring an option. Do not cache
  # such a build as the requested terminal configuration.
  ./configure "${configure_flags[@]}" 2>&1 | tee "$work/configure.log"
  if grep -q 'unrecognized options' "$work/configure.log"; then
    echo "the pinned Readline configure did not accept: ${configure_flags[*]}" >&2
    exit 1
  fi
  make -j"$(nproc)"
  make install
fi
echo "readline_configuration=${configure_flags[*]}"
echo "readline_configure_check=configure-accepted-v1"
# Check the release of the library the probe actually loads.
cat > "$work/release.c" <<'PROBE'
#include <stdio.h>

extern int rl_readline_version;

int main(void) {
    printf("%d.%d\n", rl_readline_version >> 8, rl_readline_version & 0xff);
    return 0;
}
PROBE
cc -o "$work/release" "$work/release.c" \
  -L"$prefix/lib" -Wl,-rpath,"$prefix/lib" -lreadline
# The CI shell can export shell options that the ldd script does not support.
loader_report=$(env -u SHELLOPTS ldd "$work/release")
if ! grep -Fq "=> $prefix/lib/libreadline.so." <<< "$loader_report"; then
  echo "the release probe did not load the pinned Readline library" >&2
  exit 1
fi
release=$("$work/release")
echo "readline_release=$release"
test "$release" = "$READLINE_ORACLE_VERSION"
echo "$loader_report"
if ! printf '%s\n' "$loader_report" | grep -E 'libtinfo|libncurses|libtermcap'; then
  echo "the pinned Readline build did not link a terminal-capability library" >&2
  exit 1
fi

# Record the identities only after the install and its checks succeed.
printf '%s\n' "$configure_identity" > "$configuration_marker"
printf '%s\n' "$source_identity" > "$source_marker"
echo "readline_patchlevel=$READLINE_ORACLE_PATCHLEVEL"
