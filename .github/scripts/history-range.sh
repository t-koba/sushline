#!/usr/bin/env bash
set -euo pipefail
readline="$HOME/.cache/sushline/readline-oracle"
# The compatibility row's file-range claim rests on a measurement of
# GNU's own range call, so the measurement is repeated here against
# the pinned release and the row's claim is checked there. The probe
# asks the library for the entries a range selects, which is the
# behavior the row describes.
cat > /tmp/history_range_probe.c <<'PROBE'
#include <stdio.h>
#include <stdlib.h>
#include <readline/history.h>

static void show(const char *label) {
    HIST_ENTRY **entries = history_list();
    printf("%s:", label);
    if (entries == NULL) {
        printf(" (none)\n");
        return;
    }
    for (int i = 0; entries[i] != NULL; i++) {
        printf(" {");
        for (const char *p = entries[i]->line; p != NULL && *p; p++) {
            if (*p == '\n') {
                printf("\\n");
            } else {
                putchar(*p);
            }
        }
        printf("}");
    }
    printf("\n");
}

int main(int argc, char **argv) {
    const char *path = argv[1];
    int from = atoi(argv[2]);
    int to = atoi(argv[3]);
    int multiline = atoi(argv[4]);
    history_multiline_entries = multiline;
    using_history();
    clear_history();
    read_history_range(path, from, to);
    char label[64];
    snprintf(label, sizeof label, "multiline=%d from=%d to=%d", multiline, from, to);
    show(label);
    return 0;
}
PROBE
          # The probe calls the history library, which the release ships as
# its own library beside the readline one, so the link names it
# when the pinned build produced one, and the loader is asked which
# library answered the calls. The runpath is written as the older
# DT_RPATH, which a dependency inherits, so the pinned readline
# library's own history dependency is resolved inside the prefix
# and not from the image.
history_libraries=(-lreadline)
if [ -e "$readline/lib/libhistory.so" ]; then
  history_libraries+=(-lhistory)
fi
cc -o /tmp/history_range_probe /tmp/history_range_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,--no-as-needed -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" \
  "${history_libraries[@]}"
# The probe has to link the pinned release, not the image's
# library, or the check repeats an observation made elsewhere.
# The loader's report has to name the pinned prefix for the
# libraries that carry the history code, and to name nothing else
# for them either, so a call answered by the image's history
# library stops the job. The runpath is written as the older
# DT_RPATH, which a dependency inherits, so the pinned library's own
# dependency is resolved inside the prefix as well.
loader_report=$(env -u SHELLOPTS ldd /tmp/history_range_probe)
echo "$loader_report"
history_libraries_in_report=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [ -z "$history_libraries_in_report" ]; then
  echo "the history probe loaded no readline or history library" >&2
  exit 1
fi
if printf '%s\n' "$history_libraries_in_report" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the history probe loaded a readline or history library outside the pinned prefix" >&2
  exit 1
fi
printf '#1700000000\nA0\nA1\n#1700000001\nB0\nB1\nB2\n' > /tmp/history_range_fixture
# The bounds count the file's command lines and the selected lines
# are grouped afterwards, so a range can end with a partial block.
/tmp/history_range_probe /tmp/history_range_fixture 0 3 0 | tee /tmp/history_range_per_line.out
grep -qx 'multiline=0 from=0 to=3: {A0} {A1} {B0}' /tmp/history_range_per_line.out
/tmp/history_range_probe /tmp/history_range_fixture 0 3 1 | tee /tmp/history_range_joined.out
grep -qx 'multiline=1 from=0 to=3: {A0\\nA1} {B0}' /tmp/history_range_joined.out
# The same measurement on a file whose lines are all commands, and
# on a file that begins with a command line and holds a timestamp
# record later, which are the cases the compatibility document
# names as the ones where this library and GNU differ.
printf 'C0\nC1\nC2\nC3\n' > /tmp/history_range_plain
printf 'A0\n#1700000000\nB0\n' > /tmp/history_range_late_record
/tmp/history_range_probe /tmp/history_range_plain 0 3 1 | tee /tmp/history_range_plain_joined.out
grep -qx 'multiline=1 from=0 to=3: {C0\\nC1\\nC2}' /tmp/history_range_plain_joined.out
/tmp/history_range_probe /tmp/history_range_late_record 0 3 0 | tee /tmp/history_range_late_record.out
grep -qx 'multiline=0 from=0 to=3: {A0} {#1700000000} {B0}' /tmp/history_range_late_record.out
# Both timestamped grouping modes show the blank consumes a bound;
# compare the same physical lines without timestamp records as well.
printf '#1700000000\nA0\n\nA1\n#1700000001\nB0\nB1\n' > /tmp/history_range_blank_lines
/tmp/history_range_probe /tmp/history_range_blank_lines 0 3 0 | tee /tmp/history_range_blank_lines.out
grep -qx 'multiline=0 from=0 to=3: {A0} {A1}' /tmp/history_range_blank_lines.out
/tmp/history_range_probe /tmp/history_range_blank_lines 0 3 1 | tee /tmp/history_range_blank_lines_joined.out
grep -qx 'multiline=1 from=0 to=3: {A0\\n\\nA1}' /tmp/history_range_blank_lines_joined.out
printf 'A0\n\nA1\nB0\nB1\n' > /tmp/history_range_plain_blank_lines
/tmp/history_range_probe /tmp/history_range_plain_blank_lines 0 3 0 | tee /tmp/history_range_plain_blank_lines.out
grep -qx 'multiline=0 from=0 to=3: {A0} {A1}' /tmp/history_range_plain_blank_lines.out
/tmp/history_range_probe /tmp/history_range_plain_blank_lines 0 3 1 | tee /tmp/history_range_plain_blank_lines_joined.out
grep -qx 'multiline=1 from=0 to=3: {A0\\n\\nA1}' /tmp/history_range_plain_blank_lines_joined.out
# These pinned GNU 8.3 answers are asserted for the blank-line
# edge fixtures; the compatibility document scopes each result.
{
  /tmp/history_range_probe /tmp/history_range_blank_lines 1 1 0
  /tmp/history_range_probe /tmp/history_range_blank_lines 2 1 0
  /tmp/history_range_probe /tmp/history_range_blank_lines 1 0 0
  /tmp/history_range_probe /tmp/history_range_blank_lines 1 2 0
} | tee /tmp/history_range_blank_line_edges_timestamped.out
grep -qx 'multiline=0 from=1 to=1: (none)' /tmp/history_range_blank_line_edges_timestamped.out
grep -qx 'multiline=0 from=2 to=1: {A1}' /tmp/history_range_blank_line_edges_timestamped.out
grep -qx 'multiline=0 from=1 to=0: (none)' /tmp/history_range_blank_line_edges_timestamped.out
grep -qx 'multiline=0 from=1 to=2: (none)' /tmp/history_range_blank_line_edges_timestamped.out
{
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 1 1 0
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 2 1 0
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 1 0 0
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 1 2 0
} | tee /tmp/history_range_blank_line_edges_plain.out
grep -qx 'multiline=0 from=1 to=1: (none)' /tmp/history_range_blank_line_edges_plain.out
grep -qx 'multiline=0 from=2 to=1: {A1}' /tmp/history_range_blank_line_edges_plain.out
grep -qx 'multiline=0 from=1 to=0: (none)' /tmp/history_range_blank_line_edges_plain.out
grep -qx 'multiline=0 from=1 to=2: (none)' /tmp/history_range_blank_line_edges_plain.out
# Assert pinned GNU 8.3 joined-mode results for the same boundaries.
{
  /tmp/history_range_probe /tmp/history_range_blank_lines 1 1 1
  /tmp/history_range_probe /tmp/history_range_blank_lines 2 1 1
  /tmp/history_range_probe /tmp/history_range_blank_lines 1 0 1
  /tmp/history_range_probe /tmp/history_range_blank_lines 1 2 1
} | tee /tmp/history_range_blank_line_edges_joined_timestamped.out
grep -qx 'multiline=1 from=1 to=1: {}' /tmp/history_range_blank_line_edges_joined_timestamped.out
grep -qx 'multiline=1 from=2 to=1: {A1}' /tmp/history_range_blank_line_edges_joined_timestamped.out
grep -qx 'multiline=1 from=1 to=0: {}' /tmp/history_range_blank_line_edges_joined_timestamped.out
grep -qx 'multiline=1 from=1 to=2: {}' /tmp/history_range_blank_line_edges_joined_timestamped.out
{
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 1 1 1
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 2 1 1
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 1 0 1
  /tmp/history_range_probe /tmp/history_range_plain_blank_lines 1 2 1
} | tee /tmp/history_range_blank_line_edges_joined_plain.out
grep -qx 'multiline=1 from=1 to=1: {}' /tmp/history_range_blank_line_edges_joined_plain.out
grep -qx 'multiline=1 from=2 to=1: {A1}' /tmp/history_range_blank_line_edges_joined_plain.out
grep -qx 'multiline=1 from=1 to=0: {}' /tmp/history_range_blank_line_edges_joined_plain.out
grep -qx 'multiline=1 from=1 to=2: {}' /tmp/history_range_blank_line_edges_joined_plain.out
# The installed GNU 8.2 measurements differ from the product's
# equal and reversed-bound rules; retain the pinned 8.3 answers.
{
  /tmp/history_range_probe /tmp/history_range_fixture 0 0 0
  /tmp/history_range_probe /tmp/history_range_fixture 2 2 0
  /tmp/history_range_probe /tmp/history_range_fixture 2 1 0
} | tee /tmp/history_range_edge_timestamped.out
grep -qx 'multiline=0 from=0 to=0: (none)' /tmp/history_range_edge_timestamped.out
grep -qx 'multiline=0 from=2 to=2: (none)' /tmp/history_range_edge_timestamped.out
grep -qx 'multiline=0 from=2 to=1: (none)' /tmp/history_range_edge_timestamped.out
{
  /tmp/history_range_probe /tmp/history_range_plain 0 0 0
  /tmp/history_range_probe /tmp/history_range_plain 2 2 0
  /tmp/history_range_probe /tmp/history_range_plain 2 1 0
} | tee /tmp/history_range_edge_plain.out
grep -qx 'multiline=0 from=0 to=0: {C0}' /tmp/history_range_edge_plain.out
grep -qx 'multiline=0 from=2 to=2: {C2}' /tmp/history_range_edge_plain.out
grep -qx 'multiline=0 from=2 to=1: {C2}' /tmp/history_range_edge_plain.out
# Measure bounds beyond EOF without asserting an inferred result;
# retain the pinned GNU 8.3 answers for inspection.
{
  /tmp/history_range_probe /tmp/history_range_fixture 5 9 0
  /tmp/history_range_probe /tmp/history_range_fixture 3 9 0
} | tee /tmp/history_range_oob_timestamped.out
{
  /tmp/history_range_probe /tmp/history_range_plain 4 9 0
  /tmp/history_range_probe /tmp/history_range_plain 2 9 0
} | tee /tmp/history_range_oob_plain.out
grep -qx 'multiline=0 from=5 to=9: (none)' /tmp/history_range_oob_timestamped.out
grep -qx 'multiline=0 from=3 to=9: {B1} {B2}' /tmp/history_range_oob_timestamped.out
grep -qx 'multiline=0 from=4 to=9: (none)' /tmp/history_range_oob_plain.out
grep -qx 'multiline=0 from=2 to=9: {C2} {C3}' /tmp/history_range_oob_plain.out
