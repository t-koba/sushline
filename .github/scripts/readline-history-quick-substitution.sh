#!/usr/bin/env bash
set -euo pipefail

readonly expected_sha256=fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc
if [[ "${READLINE_ORACLE_VERSION:-}" != 8.3 ||
      "${READLINE_ORACLE_PATCHLEVEL:-}" != 6 ||
      "${READLINE_ORACLE_SHA256:-}" != "$expected_sha256" ||
      "${READLINE_ORACLE_CONFIGURE_FLAGS:-}" != --with-shared-termcap-library ]]; then
  echo "the probe requires the configured Readline 8.3-p6 source and build" >&2
  exit 1
fi

readline="$HOME/.cache/sushline/readline-oracle"
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

history_libraries=(-lreadline)
if [[ -e "$readline/lib/libhistory.so" ]]; then
  history_libraries+=(-lhistory)
fi
cc -Wall -Wextra -Werror -o "$work/probe" \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,--no-as-needed -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" \
  "$script_dir/readline-history-quick-substitution.c" \
  "${history_libraries[@]}"

loader_report=$(env -u SHELLOPTS ldd "$work/probe")
echo "$loader_report"
history_libraries_in_report=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [[ -z "$history_libraries_in_report" ]]; then
  echo "the quick-substitution probe loaded no Readline or History library" >&2
  exit 1
fi
if printf '%s\n' "$history_libraries_in_report" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the quick-substitution probe loaded a library outside the pinned prefix" >&2
  exit 1
fi

actual=$(env -u SHELLOPTS "$work/probe")
printf '%s\n' "$actual"
expected='readline_release=8.3 status=1 output_hex=6563686f2062657461'
if [[ "$actual" != "$expected" ]]; then
  echo "pinned double-quoted quick substitution mismatch: expected $expected" >&2
  exit 1
fi
