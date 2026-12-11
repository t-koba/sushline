#!/usr/bin/env bash
# Pin one exact-p6 History import containing an interior blank line.
set -euo pipefail
if [ $# -ne 1 ] || { [ "$1" != primary ] && [ "$1" != replica ]; }; then
  echo 'usage: history-multiline-blank.sh <primary|replica>' >&2; exit 2
fi
out="/tmp/history_multiline_blank_$1.out"
rm -f -- "$out"
readline="$HOME/.cache/sushline/readline-oracle"
configure_flags=(--prefix="$readline" "${READLINE_ORACLE_CONFIGURE_FLAGS:-}")
source_identity="8.3-p6 fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc 21f0a03106dbe697337cd25c70eb0edbaa2bdb6d595b45f83285cdd35bac84de e27364396ba9f6debf7cbaaf1a669e2b2854241ae07f7eca74ca8a8ba0c97472 72dee13601ce38f6746eb15239999a7c56f8e1ff5eb1ec8153a1f213e4acdb29 1f189c4566aa35950964647b9ec3be1a821e42b86048129c63eb7f9d4d2f5a74 5481adbe161c9f6ba972c74db9e18c7aa351d3df3035cc4a673a1aa06247d1c6 4ebd261a608287796e171af0ea9af5a1e3122e46672accda2484b6698c47c1a4"
if [ "${READLINE_ORACLE_VERSION:-}" != 8.3 ] || \
  [ "${READLINE_ORACLE_PATCHLEVEL:-}" != 6 ] || \
  [ "${READLINE_ORACLE_SHA256:-}" != fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc ] || \
  [ ! -f "$readline/lib/libreadline.so" ] || \
  [ ! -f "$readline/lib/libhistory.so" ] || \
  [ "$(cat "$readline/build-source" 2>/dev/null)" != "$source_identity" ] || \
  [ "$(cat "$readline/build-configuration" 2>/dev/null)" != "configure-accepted-v1 ${configure_flags[*]}" ]; then
  echo 'history multiline blank-line probe requires the exact pinned Readline 8.3-p6 cache' >&2; exit 1
fi
work=$(mktemp -d /tmp/sushline-history-multiline-blank-XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cat > "$work/probe.c" <<'PROBE'
#include <stdio.h>
#include <string.h>
#include <readline/readline.h>
#include <readline/history.h>

int main(int argc, char **argv) {
    if (argc != 2 || RL_READLINE_VERSION != 0x0803 || rl_readline_version != 0x0803)
        return 2;
    using_history();
    history_comment_char = '#';
    history_multiline_entries = 1;
    int status = read_history(argv[1]);
    HIST_ENTRY **entries = history_list();
    printf("header_version=0x%04x runtime_version=0x%04x\n",
           RL_READLINE_VERSION, rl_readline_version);
    printf("multiline=%d comment_char=0x%02x status=%d entries=%d\n",
           history_multiline_entries, (unsigned char)history_comment_char,
           status, history_length);
    for (int i = 0; i < history_length; i++) {
        if (!entries || !entries[i] || !entries[i]->line) return 3;
        printf("entry[%d] bytes=%zu hex=", i, strlen(entries[i]->line));
        for (const unsigned char *p = (const unsigned char *)entries[i]->line; *p; p++)
            printf("%02x", (unsigned int)*p);
        putchar('\n');
    }
    if (entries && entries[history_length] != NULL) return 3;
    clear_history();
    return status != 0;
}
PROBE
cc -Wall -Wextra -Werror -o "$work/probe" "$work/probe.c" \
  -I"$readline/include" -L"$readline/lib" -Wl,--no-as-needed \
  -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" -lhistory -lreadline
loader_report=$(env -u SHELLOPTS ldd "$work/probe")
echo "$loader_report"
loaded=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [ -z "$loaded" ] || printf '%s\n' "$loaded" | grep -v -F "=> $readline/lib/" || \
  ! printf '%s\n' "$loaded" | grep -q libreadline || \
  ! printf '%s\n' "$loaded" | grep -q libhistory; then
  echo 'history multiline blank-line probe did not load both pinned libraries' >&2; exit 1
fi
{
  printf 'readline_release=%s patchlevel=%s source_sha256=%s\n' \
    "$READLINE_ORACLE_VERSION" "$READLINE_ORACLE_PATCHLEVEL" "$READLINE_ORACLE_SHA256"
  printf '#1700000000\nline one\n\nline two\n#1700000001\nnext\n' > "$work/input"
  printf 'fixture=timestamped-interior-blank input_bytes=%s input_hex=' "$(wc -c < "$work/input")"
  od -An -v -tx1 "$work/input" | tr -d ' \n'
  printf '\n'
  LC_ALL=C timeout 5 "$work/probe" "$work/input"
} 2>&1 | tee "$out"
grep -E '^(readline_release=|fixture=|header_version=|multiline=|entry\[)' "$out" > "$out.semantic"
diff -u .github/scripts/history-multiline-blank.expected "$out.semantic"
