#!/usr/bin/env bash
# Assert pinned GNU History 8.3 word-selection fixtures (tokenize/argument).
set -euo pipefail
if [ $# -ne 1 ] || { [ "$1" != primary ] && [ "$1" != replica ]; }; then
  echo 'usage: history-tokenize.sh <primary|replica>' >&2; exit 2
fi
out="/tmp/history_tokenize_$1.out"
rm -f -- "$out"
{
  printf 'report=%s\n' "$1"
  readline="$HOME/.cache/sushline/readline-oracle"
  configure_flags=(--prefix="$readline" "${READLINE_ORACLE_CONFIGURE_FLAGS:-}")
  if [ "${READLINE_ORACLE_VERSION:-}" != 8.3 ] || \
    [ "${READLINE_ORACLE_PATCHLEVEL:-}" != 6 ] || \
    [ "${READLINE_ORACLE_SHA256:-}" != fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc ] || \
    [ ! -f "$readline/lib/libreadline.so" ] || \
    [ ! -f "$readline/lib/libhistory.so" ] || \
    [ "$(cat "$readline/build-configuration" 2>/dev/null)" != "configure-accepted-v1 ${configure_flags[*]}" ]; then
    echo 'history tokenize probe requires the exact pinned Readline cache' >&2; exit 1
  fi
  printf 'readline_release=%s source_sha256=%s\n' "$READLINE_ORACLE_VERSION" "$READLINE_ORACLE_SHA256"
  printf 'readline_patchlevel=%s\n' "$READLINE_ORACLE_PATCHLEVEL"
  printf 'readline_configuration=%s\n' "configure-accepted-v1 ${configure_flags[*]}"
  work=$(mktemp -d /tmp/sushline-history-tokenize-XXXXXXXX)
  trap 'rm -rf -- "$work"' EXIT
  cat > "$work/probe.c" <<'PROBE'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>
#include <readline/history.h>

static void print_hex(const char *s) {
    if (s == NULL) {
        printf("(null)");
        return;
    }
    for (const unsigned char *p = (const unsigned char *)s; *p; p++)
        printf("%02x", (unsigned int)*p);
}

static void run_case(const char *label, const char *input, int first, int last) {
    printf("case=%s input_hex=", label);
    print_hex(input);
    putchar('\n');
    fflush(stdout);
    char **tokens = history_tokenize(input);
    printf("%s_tokenize:", label);
    if (tokens == NULL) {
        printf(" (null)\n");
    } else {
        int count = 0;
        while (tokens[count] != NULL)
            count++;
        printf(" count=%d", count);
        for (int i = 0; tokens[i] != NULL; i++) {
            printf(" [%d]=", i);
            print_hex(tokens[i]);
        }
        printf("\n");
        for (int i = 0; tokens[i] != NULL; i++)
            free(tokens[i]);
        free(tokens);
    }
    fflush(stdout);
    if (first >= 0) {
        char *word = history_arg_extract(first, last, input);
        printf("%s_arg%d_%d_hex=", label, first, last);
        if (word != NULL) {
            print_hex(word);
            printf("\n");
            free(word);
        } else {
            printf("(null)\n");
        }
        fflush(stdout);
    }
}

int main(void) {
    printf("header_version=0x%04x runtime_version=0x%04x\n",
           RL_READLINE_VERSION, rl_readline_version);
    if (RL_READLINE_VERSION != 0x0803 || rl_readline_version != 0x0803)
        return 2;
    using_history();
    /* Default whitespace classes: only space, tab, and LF separate words. */
    run_case("ws_formfeed", "echo a\x0c" "b", -1, -1);
    run_case("ws_cr", "echo a\rb", -1, -1);
    run_case("ws_vt", "echo a\x0b" "b", -1, -1);
    run_case("ws_space", "echo a b", -1, -1);
    run_case("ws_tab", "echo a\tb", -1, -1);
    run_case("ws_lf", "echo a\nb", -1, -1);
    run_case("ws_event", "echo a\x0c" "b other", 1, 1);
    /* Range boundaries and the GNU '$' (ASCII 36) last-word sentinel. */
    run_case("arg_end_oob", "echo alpha beta", 1, 3);
    run_case("arg_reversed", "echo alpha beta", 2, 1);
    run_case("arg_last_word", "echo alpha beta", '$', '$');
    run_case("arg_to_last", "echo alpha beta", 1, '$');
    /* Comment-looking words stay words for History word selection. */
    run_case("comment_basic", "echo #comment trailing", 1, 2);
    run_case("comment_lead", "#comment trailing", -1, -1);
    run_case("comment_embedded", "echo foo#bar tail", -1, -1);
    /* Nested command delimiters scan for their balanced closers. */
    run_case("nested_dquote_paren", "echo $(echo \")\" a) z", -1, -1);
    run_case("nested_backtick_dquote", "echo $(echo `printf \")\"` a) z", 1, 1);
    run_case("nested_dquote", "echo $(echo \"a b\") z", -1, -1);
    run_case("nested_paren", "echo $(echo a b) z", -1, -1);
    run_case("nested_process", "echo <(echo a b) z", -1, -1);
    run_case("nested_backtick", "echo `echo a b` z", -1, -1);
    /* Extended-glob-shaped words stay together; this is History word
       handling, not shell parsing or glob expansion. */
    run_case("extglob_at", "echo @(a b) z", 1, 1);
    run_case("extglob_bang", "echo !(a b) z", 1, 1);
    run_case("extglob_ques", "echo ?(a b) z", 1, 1);
    run_case("extglob_plus", "echo +(a b) z", 1, 1);
    run_case("extglob_star", "echo *(a b) z", 1, 1);
    run_case("extglob_nested", "echo @((a b) c) z", 1, 1);
    run_case("extglob_quoted", "echo '@(a b)' z", 1, 1);
    run_case("extglob_escaped", "echo \\@(a b) z", 1, 1);
    run_case("extglob_dollar_paren", "echo $(a b) z", 1, 1);
    run_case("extglob_process", "echo <(a b) z", 1, 1);
    run_case("extglob_arith", "echo $((1 + 2)) z", 1, 1);
    clear_history();
    return 0;
}
PROBE
  timeout 20 cc -Wall -Wextra -Werror -o "$work/probe" "$work/probe.c" \
    -I"$readline/include" -L"$readline/lib" -Wl,--no-as-needed \
    -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" -lhistory -lreadline
  loader_report=$(env -u SHELLOPTS timeout 5 ldd "$work/probe")
  echo "$loader_report"
  loaded=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
  if [ -z "$loaded" ] || printf '%s\n' "$loaded" | grep -v -F "=> $readline/lib/" || \
    ! printf '%s\n' "$loaded" | grep -q libreadline || \
    ! printf '%s\n' "$loaded" | grep -q libhistory; then
    echo 'history tokenize probe did not load both pinned libraries' >&2; exit 1
  fi
  echo 'pinned_library_paths=validated'
  sha256sum "$readline/lib/libhistory.so" "$readline/lib/libreadline.so"
  LC_ALL=C timeout 5 "$work/probe"
} 2>&1 | tee "$out"
grep -qx 'report='"$1" "$out"
grep -qx 'readline_release=8.3 source_sha256=fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc' "$out"
grep -qx 'readline_patchlevel=6' "$out"
grep -qx 'pinned_library_paths=validated' "$out"
grep -qx 'header_version=0x0803 runtime_version=0x0803' "$out"
for label in ws_formfeed ws_cr ws_vt ws_space ws_tab ws_lf ws_event arg_end_oob arg_reversed arg_last_word arg_to_last comment_basic comment_lead comment_embedded nested_dquote_paren nested_backtick_dquote nested_dquote nested_paren nested_process nested_backtick extglob_at extglob_bang extglob_ques extglob_plus extglob_star extglob_nested extglob_quoted extglob_escaped extglob_dollar_paren extglob_process extglob_arith; do
  grep -q "^case=$label input_hex=" "$out"
  grep -q "^${label}_tokenize:" "$out"
done
for label in ws_event arg_end_oob arg_reversed arg_last_word arg_to_last comment_basic nested_backtick_dquote extglob_at extglob_bang extglob_ques extglob_plus extglob_star extglob_nested extglob_quoted extglob_escaped extglob_dollar_paren extglob_process extglob_arith; do
  grep -Eq "^${label}_arg[0-9]+_[0-9]+_hex=" "$out"
done
