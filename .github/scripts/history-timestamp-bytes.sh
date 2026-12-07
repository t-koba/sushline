#!/usr/bin/env bash
# Records raw timestamp bytes and comment-marker behavior from pinned GNU History.
# Assertions are limited to the probe guards; no expected GNU behavior is assumed.
set -euo pipefail
report=/tmp/history_timestamp_bytes.out
rm -f -- "$report"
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
  echo 'history timestamp bytes probe requires the exact pinned Readline cache' >&2; exit 1
fi
work=$(mktemp -d /tmp/sushline-history-timestamp-bytes-XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cat > "$work/probe.c" <<'PROBE'
#include <stdio.h>
#include <string.h>
#include <readline/readline.h>
#include <readline/history.h>

static void print_field(const char *label, const char *s) {
    if (s == NULL) {
        printf(" %s_present=0 %s_bytes=0 %s_hex=(null)", label, label, label);
        return;
    }
    printf(" %s_present=1 %s_bytes=%zu %s_hex=", label, label, strlen(s), label);
    for (const unsigned char *p = (const unsigned char *)s; *p; p++)
        printf("%02x", (unsigned int)*p);
}

static int report_entries(const char *operation) {
    HIST_ENTRY **entries = history_list();
    printf("%s entries=%d\n", operation, history_length);
    for (int i = 0; i < history_length; i++) {
        if (!entries || !entries[i])
            return 3;
        printf("entry[%d]", i);
        print_field("line", entries[i]->line);
        print_field("timestamp", entries[i]->timestamp);
        putchar('\n');
    }
    if (entries && entries[history_length] != NULL)
        return 3;
    return 0;
}

static void report_state(const char *stage) {
    printf("state=%s history_comment_char=0x%02x history_multiline_entries=%d history_write_timestamps=%d history_length=%d\n",
           stage, (unsigned char)history_comment_char, history_multiline_entries,
           history_write_timestamps, history_length);
}

static int dump_file(const char *operation, const char *path) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        printf("%s available=0\n", operation);
        return 0;
    }
    printf("%s bytes=", operation);
    unsigned char buffer[4096];
    size_t total = 0, count;
    char hex[8192];
    size_t hex_len = 0;
    while ((count = fread(buffer, 1, sizeof(buffer), file)) > 0) {
        total += count;
        for (size_t i = 0; i < count; i++) {
            if (hex_len + 2 >= sizeof(hex))
                return 3;
            hex_len += (size_t)snprintf(hex + hex_len, sizeof(hex) - hex_len,
                                        "%02x", (unsigned int)buffer[i]);
        }
    }
    int read_error = ferror(file);
    int close_error = fclose(file);
    if (read_error || close_error != 0)
        return 3;
    printf("%zu hex=%s\n", total, hex_len ? hex : "");
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 7 && argc != 6 && argc != 5)
        return 2;
    printf("header_version=0x%04x runtime_version=0x%04x\n",
           RL_READLINE_VERSION, rl_readline_version);
    if (RL_READLINE_VERSION != 0x0803 || rl_readline_version != 0x0803)
        return 2;
    using_history();
    printf("history_comment_char_default=0x%02x\n",
           (unsigned char)history_comment_char);
    if (argc == 5) {
        if (strcmp(argv[1], "--hash-lead-read-test") == 0) {
            int use_hash;
            if (strcmp(argv[2], "default") == 0)
                use_hash = 0;
            else if (strcmp(argv[2], "hash") == 0)
                use_hash = 1;
            else
                return 2;
            if (use_hash)
                history_comment_char = '#';
            printf("history_comment_char_selected=0x%02x\n",
                   (unsigned char)history_comment_char);
            printf("operation=read_history_hash_lead_isolated fixture=%s history_comment_char_selected=0x%02x ",
                   argv[3], (unsigned char)history_comment_char);
            int status = read_history(argv[4]);
            printf("status=%d ", status);
            int failed = report_entries("read_history_hash_lead_isolated_report");
            return failed;
        }
        if (strcmp(argv[1], "--multiline-test") == 0) {
            int setting;
            if (strcmp(argv[2], "0") == 0)
                setting = 0;
            else if (strcmp(argv[2], "1") == 0)
                setting = 1;
            else if (strcmp(argv[2], "2") == 0)
                setting = 2;
            else
                return 2;
            history_comment_char = '!';
            history_write_timestamps = 0;
            history_multiline_entries = setting;
            printf("history_comment_char_selected=0x%02x\n",
                   (unsigned char)history_comment_char);
            printf("history_multiline_entries_set=%d\n", setting);
            report_state("multiline_control_before_read");
            printf("operation=read_history_multiline_control fixture=%s ", argv[3]);
            int status = read_history(argv[4]);
            printf("status=%d ", status);
            int failed = report_entries("read_history_multiline_control_report");
            if (failed)
                return failed;
            report_state("multiline_control_after_read");
            return 0;
        }
        if (strcmp(argv[1], "--read-test") != 0)
            return 2;
        int setting;
        if (strcmp(argv[2], "0") == 0)
            setting = 0;
        else if (strcmp(argv[2], "1") == 0)
            setting = 1;
        else
            return 2;
        history_comment_char = '!';
        history_write_timestamps = setting;
        printf("history_comment_char_nondefault=0x%02x\n",
               (unsigned char)history_comment_char);
        printf("history_multiline_entries=%d\n", history_multiline_entries);
        printf("operation=read_history_isolated fixture=%s history_write_timestamps=%d history_multiline_entries=%d ",
               argv[3], setting, history_multiline_entries);
        int status = read_history(argv[4]);
        printf("status=%d ", status);
        int failed = report_entries("read_history_isolated_report");
        return failed;
    }
    if (argc == 7 && strcmp(argv[1], "--write-timestamps-test") == 0) {
        int setting;
        if (strcmp(argv[2], "0") == 0)
            setting = 0;
        else if (strcmp(argv[2], "1") == 0)
            setting = 1;
        else
            return 2;
        const char *read_operation;
        const char *report_operation;
        const char *write_operation;
        const char *dump_operation;
        if (strcmp(argv[3], "default") == 0) {
            history_comment_char = 0;
            read_operation = "read_history_write_isolated";
            report_operation = "read_history_write_isolated_report";
            write_operation = "write_history_write_isolated";
            dump_operation = "operation=write_history_write_isolated_output";
        } else if (strcmp(argv[3], "bang") == 0) {
            history_comment_char = '!';
            read_operation = "read_history_write_bang_isolated";
            report_operation = "read_history_write_bang_isolated_report";
            write_operation = "write_history_write_bang_isolated";
            dump_operation = "operation=write_history_write_bang_isolated_output";
        } else
            return 2;
        history_write_timestamps = setting;
        printf("history_comment_char_selected=0x%02x\n",
               (unsigned char)history_comment_char);
        printf("operation=%s fixture=%s history_write_timestamps=%d ",
               read_operation, argv[4], setting);
        int status = read_history(argv[5]);
        printf("status=%d ", status);
        int failed = report_entries(report_operation);
        if (failed)
            return failed;
        int write_status = write_history(argv[6]);
        printf("operation=%s timestamps=%d status=%d\n",
               write_operation, setting, write_status);
        failed = dump_file(dump_operation, argv[6]);
        return failed;
    }
    if (argc == 6 && strcmp(argv[1], "--sequence-test") == 0) {
        if (strcmp(argv[2], "bang-prefix") == 0) {
            int setting;
            if (strcmp(argv[3], "0") == 0)
                setting = 0;
            else if (strcmp(argv[3], "1") == 0)
                setting = 1;
            else
                return 2;
            history_comment_char = '!';
            history_write_timestamps = setting;
            printf("sequence=bang-prefix history_write_timestamps=%d\n", setting);
            report_state("bang_prefix_before_read_marker_bang");
            int bang_status = read_history(argv[4]);
            printf("operation=sequence_read_marker_bang status=%d ", bang_status);
            int failed = report_entries("sequence_read_marker_bang_report");
            if (failed)
                return failed;
            report_state("bang_prefix_after_read_marker_bang");
            report_state("bang_prefix_before_clear");
            clear_history();
            report_state("bang_prefix_after_clear");
            report_state("bang_prefix_before_read_mismatched_marker_hash");
            int hash_status = read_history(argv[5]);
            printf("operation=sequence_read_mismatched_marker_hash status=%d ", hash_status);
            failed = report_entries("sequence_mismatched_marker_hash_report");
            if (failed)
                return failed;
            report_state("bang_prefix_after_read_mismatched_marker_hash");
            return 0;
        }
        if (strcmp(argv[2], "write-prefix") == 0) {
            report_state("write_prefix_before_read_initial");
            int initial_status = read_history(argv[3]);
            printf("operation=write_prefix_read_initial status=%d ", initial_status);
            int failed = report_entries("write_prefix_read_initial_report");
            if (failed)
                return failed;
            report_state("write_prefix_after_read_initial");
            history_write_timestamps = 1;
            report_state("write_prefix_after_set_write_timestamps");
            int write_status = write_history(argv[4]);
            printf("operation=write_prefix_write_initial timestamps=1 status=%d\n", write_status);
            failed = dump_file("operation=write_prefix_output", argv[4]);
            if (failed)
                return failed;
            report_state("write_prefix_after_write_initial");
            report_state("write_prefix_before_clear_after_write");
            clear_history();
            report_state("write_prefix_after_clear_after_write");
            report_state("write_prefix_before_read_written_file");
            int reread_status = read_history(argv[4]);
            printf("operation=write_prefix_read_written status=%d ", reread_status);
            failed = report_entries("write_prefix_read_written_report");
            if (failed)
                return failed;
            report_state("write_prefix_after_read_written");
            report_state("write_prefix_before_clear_before_mismatch");
            clear_history();
            report_state("write_prefix_after_clear_before_mismatch");
            history_comment_char = '!';
            report_state("write_prefix_after_set_bang_marker");
            report_state("write_prefix_before_read_mismatched_marker_hash");
            int hash_status = read_history(argv[5]);
            printf("operation=write_prefix_read_mismatched_marker_hash status=%d ", hash_status);
            failed = report_entries("write_prefix_mismatched_marker_hash_report");
            if (failed)
                return failed;
            report_state("write_prefix_after_read_mismatched_marker_hash");
            return 0;
        }
        return 2;
    }
    if (argc != 6)
        return 2;
    report_state("stateful_before_read_initial");
    int read_status = read_history(argv[1]);
    printf("operation=read_history status=%d ", read_status);
    int failed = report_entries("read_history_report");
    if (failed)
        return failed;
    report_state("stateful_after_read_initial");
    history_write_timestamps = 1;
    report_state("stateful_after_set_write_timestamps");
    report_state("stateful_before_write_initial");
    int write_status = write_history(argv[2]);
    printf("operation=write_history timestamps=1 status=%d\n", write_status);
    failed = dump_file("operation=write_history_output", argv[2]);
    if (failed)
        return failed;
    report_state("stateful_after_write_initial");
    report_state("stateful_before_clear_after_write");
    clear_history();
    report_state("stateful_after_clear_after_write");
    report_state("stateful_before_read_reread");
    int reread_status = read_history(argv[2]);
    printf("operation=read_history_reread status=%d ", reread_status);
    failed = report_entries("read_history_reread_report");
    if (failed)
        return failed;
    report_state("stateful_after_read_reread");
    report_state("stateful_before_clear_after_reread");
    clear_history();
    report_state("stateful_after_clear_after_reread");

    history_comment_char = '!';
    printf("history_comment_char_nondefault=0x%02x\n",
           (unsigned char)history_comment_char);
    report_state("stateful_before_read_marker_bang");
    int bang_status = read_history(argv[3]);
    printf("operation=read_history_nondefault_marker_bang status=%d ", bang_status);
    failed = report_entries("read_history_nondefault_marker_bang_report");
    if (failed)
        return failed;
    report_state("stateful_after_read_marker_bang");
    report_state("stateful_before_clear_after_marker_bang");
    clear_history();
    report_state("stateful_after_clear_after_marker_bang");
    report_state("stateful_before_read_marker_hash");
    int hash_status = read_history(argv[4]);
    printf("operation=read_history_nondefault_marker_hash status=%d ", hash_status);
    failed = report_entries("read_history_nondefault_marker_hash_report");
    if (failed)
        return failed;
    report_state("stateful_after_read_marker_hash");
    report_state("stateful_before_clear_after_marker_hash");
    clear_history();
    report_state("stateful_after_clear_after_marker_hash");
    report_state("stateful_before_read_marker_later");
    int later_status = read_history(argv[5]);
    printf("operation=read_history_nondefault_marker_after_command status=%d ",
           later_status);
    failed = report_entries("read_history_nondefault_marker_after_command_report");
    if (failed)
        return failed;
    report_state("stateful_after_read_marker_later");
    report_state("stateful_before_final_clear");
    clear_history();
    report_state("stateful_after_final_clear");
    return 0;
}
PROBE
cc -Wall -Wextra -Werror -o "$work/probe" "$work/probe.c" \
  -I"$readline/include" -L"$readline/lib" -Wl,--no-as-needed \
  -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" -lhistory -lreadline
loader_report=$(env -u SHELLOPTS ldd "$work/probe")
loaded=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [ -z "$loaded" ] || printf '%s\n' "$loaded" | grep -v -F "=> $readline/lib/" || \
  ! printf '%s\n' "$loaded" | grep -q libreadline || \
  ! printf '%s\n' "$loaded" | grep -q libhistory; then
  echo 'history timestamp bytes probe did not load both pinned libraries' >&2; exit 1
fi
{
  printf 'readline_release=%s source_sha256=%s\n' "$READLINE_ORACLE_VERSION" "$READLINE_ORACLE_SHA256"
  printf 'readline_patchlevel=%s\n' "$READLINE_ORACLE_PATCHLEVEL"
  printf 'readline_configuration=configure-accepted-v1 --prefix=<pinned-cache> %s\n' \
    "${READLINE_ORACLE_CONFIGURE_FLAGS:-}"
  printf 'pinned_libraries=validated\n'
  # The timestamp record carries a non-UTF-8 byte; input fixtures are reported
  # only as hex so the measurement preserves their exact contents.
  printf '#1700000000\xff\nplain-entry\n' > "$work/fixture"
  printf 'input_bytes=%s input_hex=' "$(wc -c < "$work/fixture")"
  od -An -v -tx1 "$work/fixture" | tr -d ' \n'
  printf '\n'
  printf '!1700000000\nbang-entry\n' > "$work/marker-bang"
  printf '#1700000000\nhash-entry\n' > "$work/marker-hash"
  printf 'plain-first\n!1700000000\nbang-later\n' > "$work/marker-later"
  printf 'plain-first\n#1700000000\nhash-later\n' > "$work/marker-hash-later"
  printf 'plain-first\n' > "$work/plain-control"
  printf 'marker_bang_input_bytes=%s marker_bang_input_hex=' "$(wc -c < "$work/marker-bang")"
  od -An -v -tx1 "$work/marker-bang" | tr -d ' \n'
  printf '\n'
  printf 'marker_hash_input_bytes=%s marker_hash_input_hex=' "$(wc -c < "$work/marker-hash")"
  od -An -v -tx1 "$work/marker-hash" | tr -d ' \n'
  printf '\n'
  printf 'marker_later_input_bytes=%s marker_later_input_hex=' "$(wc -c < "$work/marker-later")"
  od -An -v -tx1 "$work/marker-later" | tr -d ' \n'
  printf '\n'
  printf 'marker_hash_later_input_bytes=%s marker_hash_later_input_hex=' "$(wc -c < "$work/marker-hash-later")"
  od -An -v -tx1 "$work/marker-hash-later" | tr -d ' \n'
  printf '\n'
  printf 'plain_control_input_bytes=%s plain_control_input_hex=' "$(wc -c < "$work/plain-control")"
  od -An -v -tx1 "$work/plain-control" | tr -d ' \n'
  printf '\n'
  LC_ALL=C timeout 5 "$work/probe" "$work/fixture" "$work/written" \
    "$work/marker-bang" "$work/marker-hash" "$work/marker-later"
  # Isolate the two earlier-operation prefixes that precede the reused read.
  # Each command starts a new process; only the named prefix is carried over.
  for setting in 0 1; do
    LC_ALL=C timeout 5 "$work/probe" --sequence-test bang-prefix "$setting" \
      "$work/marker-bang" "$work/marker-hash"
  done
  LC_ALL=C timeout 5 "$work/probe" --sequence-test write-prefix \
    "$work/fixture" "$work/write-prefix-history" "$work/marker-hash"
  printf 'written_bytes=%s written_hex=' "$(wc -c < "$work/written")"
  od -An -v -tx1 "$work/written" | tr -d ' \n'
  printf '\n'
  # Each invocation starts a new process, isolating the read-time setting.
  for setting in 0 1; do
    LC_ALL=C timeout 5 "$work/probe" --read-test "$setting" marker-later \
      "$work/marker-later"
    LC_ALL=C timeout 5 "$work/probe" --read-test "$setting" plain-control \
      "$work/plain-control"
    # This exact mismatched-marker fixture gets its own fresh process so the
    # earlier reads/writes cannot carry history state into the observation.
    LC_ALL=C timeout 5 "$work/probe" --read-test "$setting" mismatched-marker-hash \
      "$work/marker-hash"
  done
  # Each invocation starts a new process with identical marker and write-time
  # settings, isolating the explicit history_multiline_entries value.
  for setting in 0 1 2; do
    LC_ALL=C timeout 5 "$work/probe" --multiline-test "$setting" \
      mismatched-marker-hash "$work/marker-hash"
  done
  # Each invocation starts a new process, isolating the comment-char setting.
  for mode in default hash; do
    LC_ALL=C timeout 5 "$work/probe" --hash-lead-read-test "$mode" hash-lead \
      "$work/marker-hash-later"
  done
  # Each invocation starts a new process with the default marker mode,
  # isolating the write-time timestamp setting.
  for setting in 0 1; do
    LC_ALL=C timeout 5 "$work/probe" --write-timestamps-test "$setting" default plain-control \
      "$work/plain-control" "$work/written-write-${setting}-plain-control"
    LC_ALL=C timeout 5 "$work/probe" --write-timestamps-test "$setting" default hash-lead \
      "$work/marker-hash-later" "$work/written-write-${setting}-hash-lead"
  done
  # Each invocation starts a new process with the bang marker mode
  # (history_comment_char='!'), isolating the write-time timestamp setting
  # for the exact bang-later fixture.
  for setting in 0 1; do
    LC_ALL=C timeout 5 "$work/probe" --write-timestamps-test "$setting" bang marker-later \
      "$work/marker-later" "$work/written-write-bang-${setting}-marker-later"
  done
} 2>&1 | tee "$report"
