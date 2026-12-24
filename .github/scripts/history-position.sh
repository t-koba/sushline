#!/usr/bin/env bash
set -euo pipefail
readline="$HOME/.cache/sushline/readline-oracle"
# The compatibility rows record how the history library numbers its
# entries and in which order it reads the two integers of
# history_search_pos, so the measurement is repeated here against
# the pinned release and the rows' claims are checked there.
cat > /tmp/history_position_probe.c <<'PROBE'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/history.h>

static const char *entry_at(int position) {
    HIST_ENTRY *entry = history_get(position);
    return entry ? entry->line : "(null)";
}

static void seed_history(void) {
    add_history("alpha");
    add_history("beta");
    add_history("alpha gamma");
}

static int measure_append_position(const char *name) {
    int position;
    if (strcmp(name, "middle") == 0)
        position = 1;
    else if (strcmp(name, "end") == 0)
        position = 3;
    else
        return 2;

    using_history();
    seed_history();
    int positioned = history_set_pos(position);
    HIST_ENTRY *before = current_history();
    if (positioned != 1 || where_history() != position)
        return 3;
    if ((position == 1 && (!before || strcmp(before->line, "beta") != 0)) ||
        (position == 3 && before != NULL))
        return 4;

    printf("fixture: %s\n", name);
    printf("before_position: %d\n", where_history());
    printf("before_current: %s\n", before ? before->line : "(null)");
    add_history("delta");
    printf("after_length: %d\n", history_length);
    printf("after_position: %d\n", where_history());
    HIST_ENTRY *after = current_history();
    printf("after_current: %s\n", after ? after->line : "(null)");
    HIST_ENTRY *previous = previous_history();
    printf("previous_entry: %s\n", previous ? previous->line : "(null)");
    printf("after_previous_position: %d\n", where_history());
    return 0;
}

static int measure_fresh_appends(void) {
    static const char *lines[] = {"alpha", "beta", "alpha gamma", "delta"};
    static const char *labels[] = {"alpha", "beta", "gamma", "delta"};
    using_history();
    printf("initial_length: %d\n", history_length);
    printf("initial_position: %d\n", where_history());
    HIST_ENTRY *initial = current_history();
    printf("initial_current: %s\n", initial ? initial->line : "(null)");
    for (size_t index = 0; index < sizeof(lines) / sizeof(lines[0]); ++index) {
        add_history(lines[index]);
        HIST_ENTRY *current = current_history();
        printf("after_%s_length: %d\n", labels[index], history_length);
        printf("after_%s_position: %d\n", labels[index], where_history());
        printf("after_%s_current: %s\n", labels[index], current ? current->line : "(null)");
    }
    HIST_ENTRY *previous = previous_history();
    printf("previous_entry: %s\n", previous ? previous->line : "(null)");
    printf("after_previous_position: %d\n", where_history());
    return 0;
}

static void print_stifled_snapshot(const char *fixture, const char *stage) {
    HIST_ENTRY **list = history_list();
    int pos = where_history();
    HIST_ENTRY *current = pos >= 0 && pos < history_length ? list[pos] : NULL;
    printf("%s %s: length=%d position=%d first=%s second=%s current=%s\n",
           fixture, stage, history_length, where_history(),
           history_length > 0 ? list[0]->line : "(null)",
           history_length > 1 ? list[1]->line : "(null)",
           current ? current->line : "(null)");
}

static int measure_stifled(const char *fixture) {
    using_history();
    if (strcmp(fixture, "stifle0") == 0 || strcmp(fixture, "stifle1") == 0) {
        stifle_history(fixture[6] - '0');
        add_history("alpha");
        print_stifled_snapshot(fixture, "alpha");
        add_history("beta");
        print_stifled_snapshot(fixture, "beta");
    } else if (strcmp(fixture, "stifle1-end") == 0) {
        add_history("alpha");
        add_history("beta");
        add_history("gamma");
        stifle_history(1);
        if (!history_set_pos(1))
            return 3;
        print_stifled_snapshot(fixture, "before");
        add_history("delta");
        print_stifled_snapshot(fixture, "after");
    } else if (strcmp(fixture, "stifle2-seq") == 0) {
        stifle_history(2);
        add_history("alpha");
        print_stifled_snapshot(fixture, "alpha");
        add_history("beta");
        print_stifled_snapshot(fixture, "beta");
        add_history("gamma");
        print_stifled_snapshot(fixture, "gamma");
    } else if (strncmp(fixture, "stifle2-", 8) == 0 &&
               strlen(fixture) == 9 && fixture[8] >= '0' && fixture[8] <= '2') {
        int position = fixture[8] - '0';
        add_history("alpha");
        add_history("beta");
        add_history("gamma");
        stifle_history(2);
        if (!history_set_pos(position))
            return 3;
        print_stifled_snapshot(fixture, "before");
        add_history("delta");
        print_stifled_snapshot(fixture, "after");
    } else {
        return 2;
    }
    HIST_ENTRY *previous = previous_history();
    printf("%s previous: position=%d entry=%s\n", fixture, where_history(),
           previous ? previous->line : "(null)");
    return 0;
}

static int measure_preserved(int limit, int pos) {
    using_history();
    add_history("alpha"); add_history("beta"); add_history("gamma");
    if (!history_set_pos(pos)) return 3;
    stifle_history(limit);
    print_stifled_snapshot("preserve", "stifle");
    HISTORY_STATE *state = history_get_history_state();
    printf("preserve state: offset=%d length=%d\n", state->offset, state->length);
    history_set_pos(0);
    history_set_history_state(state);
    printf("preserve restored: offset=%d length=%d\n", where_history(), history_length);
    free(state);
    add_history("delta");
    print_stifled_snapshot("preserve", "append");
    return 0;
}

static int measure_removal(int pos, int index, int stifled) {
    using_history();
    add_history("A"); add_history("B"); add_history("C"); add_history("D");
    if (!history_set_pos(pos)) return 3;
    if (stifled) stifle_history(2);
    HIST_ENTRY *removed = remove_history(index);
    if (!removed) return 4;
    int after = where_history();
    HIST_ENTRY *current = after >= 0 && after < history_length ? current_history() : NULL;
    HIST_ENTRY **list = history_list();
    printf("stifled=%d start=%d remove=%d removed=%s position=%d length=%d current=%s list=",
           stifled, pos, index, removed->line, after, history_length,
           current ? current->line : "(null)");
    for (int i = 0; i < history_length; ++i)
        printf("%s%s", i ? "," : "", list[i]->line);
    putchar('\n');
    free_history_entry(removed);
    return 0;
}

static int measure_replacement(int pos, int index, int stifled) {
    using_history();
    add_history("A"); add_history("B"); add_history("C"); add_history("D");
    if (!history_set_pos(pos)) return 3;
    if (stifled) stifle_history(2);
    if (where_history() != pos) return 4;
    HIST_ENTRY *old = replace_history_entry(index, "R", NULL);
    int after = where_history();
    HIST_ENTRY *current = after >= 0 && after < history_length ? current_history() : NULL;
    HIST_ENTRY **list = history_list();
    printf("stifled=%d start=%d replace=%d old=%s position=%d length=%d current=%s list=",
           stifled, pos, index, old ? old->line : "(null)", after, history_length,
           current ? current->line : "(null)");
    for (int i = 0; i < history_length; ++i)
        printf("%s%s", i ? "," : "", list[i]->line);
    putchar('\n');
    if (old) free_history_entry(old);
    return 0;
}

static int measure_unstifle(int limit, int pos) {
    using_history();
    add_history("A"); add_history("B"); add_history("C"); add_history("D");
    if (!history_set_pos(pos)) return 3;
    stifle_history(limit);
    int result = unstifle_history();
    int after = where_history();
    HIST_ENTRY *current = after >= 0 && after < history_length ? current_history() : NULL;
    HIST_ENTRY **list = history_list();
    printf("limit=%d start=%d result=%d stifled=%d position=%d length=%d current=%s list=",
           limit, pos, result, history_is_stifled(), after, history_length,
           current ? current->line : "(null)");
    for (int i = 0; i < history_length; ++i)
        printf("%s%s", i ? "," : "", list[i]->line);
    putchar('\n');
    return 0;
}

static int measure_set_pos(int count, int start, int target) {
    using_history();
    if (count) { add_history("A"); add_history("B"); add_history("C"); }
    else { add_history("A"); clear_history(); } /* Initialized empty history. */
    if (!history_set_pos(start) || where_history() != start) return 3;
    int result = history_set_pos(target);
    int after = where_history();
    HIST_ENTRY *current = after >= 0 && after < history_length ? current_history() : NULL;
    printf("count=%d start=%d target=%d result=%d position=%d current=%s\n",
           count, start, target, result, after, current ? current->line : "(null)");
    return 0;
}

static int measure_navigation(const char *direction, int start) {
    using_history();
    add_history("A"); add_history("B"); add_history("C");
    if (start < 0 || start > history_length ||
        !history_set_pos(start) || where_history() != start) return 3;
    HIST_ENTRY *entry;
    if (strcmp(direction, "previous") == 0) entry = previous_history();
    else if (strcmp(direction, "next") == 0) entry = next_history();
    else return 2;
    printf("direction=%s start=%d entry=%s position=%d\n",
           direction, start, entry ? entry->line : "(null)", where_history());
    return 0;
}

static int measure_search_pos(void) {
    static const struct {
        const char *name, *needle;
        int direction, pos;
    } cases[] = {
        {"pos0_previous", "needle", -1, 0},
        {"pos0_next", "needle", 1, 0},
        {"pos3_previous", "needle", -1, 3},
        {"pos3_next_miss", "needle", 1, 3},
        {"pos99_previous_fallback", "needle", -1, 99},
        {"pos99_next_fallback", "needle", 1, 99},
        {"pos99_previous_miss", "missing", -1, 99},
    };
    using_history();
    add_history("needle first"); add_history("middle"); add_history("needle last");
    if (!history_set_pos(1) || where_history() != 1) return 3;
    for (size_t i = 0; i < sizeof(cases) / sizeof(cases[0]); ++i) {
        int before = where_history();
        int result = history_search_pos(cases[i].needle, cases[i].direction, cases[i].pos);
        int after = where_history();
        printf("case=%s before=%d result=%d after=%d\n", cases[i].name, before, result, after);
    }
    return 0;
}

static int measure_clear(int limit, int pos) {
    using_history();
    add_history("A"); add_history("B"); add_history("C"); add_history("D");
    if (!history_set_pos(pos)) return 3;
    if (limit >= 0) stifle_history(limit);
    if (where_history() != pos) return 4;
    clear_history();
    printf("limit=%d start=%d position=%d length=%d stifled=%d\n",
           limit, pos, where_history(), history_length, !!history_is_stifled());
    return 0;
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "search-pos") == 0)
        return measure_search_pos();
    if (argc == 4 && strcmp(argv[1], "navigate") == 0)
        return measure_navigation(argv[2], atoi(argv[3]));
    if (argc == 5 && strcmp(argv[1], "set-pos") == 0)
        return measure_set_pos(atoi(argv[2]), atoi(argv[3]), atoi(argv[4]));
    if (argc == 4 && strcmp(argv[1], "clear") == 0)
        return measure_clear(atoi(argv[2]), atoi(argv[3]));
    if (argc == 4 && strcmp(argv[1], "unstifle") == 0)
        return measure_unstifle(atoi(argv[2]), atoi(argv[3]));
    if (argc == 5 && strcmp(argv[1], "replace") == 0)
        return measure_replacement(atoi(argv[2]), atoi(argv[3]), atoi(argv[4]));
    if (argc == 5 && strcmp(argv[1], "remove") == 0)
        return measure_removal(atoi(argv[2]), atoi(argv[3]), atoi(argv[4]));
    if (argc == 4 && strcmp(argv[1], "preserve") == 0)
        return measure_preserved(atoi(argv[2]), atoi(argv[3]));
    if (argc == 2 && strncmp(argv[1], "stifle", 6) == 0)
        return measure_stifled(argv[1]);
    if (argc == 2 && strcmp(argv[1], "init") == 0)
        return measure_fresh_appends();
    if (argc == 2)
        return measure_append_position(argv[1]);
    if (argc != 1)
        return 2;

    using_history();
    seed_history();
    printf("get_zero: %s\n", entry_at(0));
    printf("get_one: %s\n", entry_at(1));
    printf("get_two: %s\n", entry_at(2));
    /* The two integers are read as the direction first and the
       position second: a negative in the second slot searches
       backwards from the position the third slot names. */
    printf("backwards_from_first: %d\n", history_search_pos("gamma", -1, 0));
    printf("forwards_from_first: %d\n", history_search_pos("gamma", 0, 0));
    printf("from_first: %d\n", history_search_pos("alpha", 1, 0));
    printf("from_second: %d\n", history_search_pos("alpha", 1, 1));
    return 0;
}
PROBE
# The probe calls the history library, which the release ships as
# its own library beside the readline one, so the link names it
# when the pinned build produced one, and the loader is asked
# which library answered the calls. The runpath is written as the
# older DT_RPATH, which a dependency inherits, so the pinned
# readline library's own history dependency is resolved inside
# the prefix and not from the image.
history_libraries=(-lreadline)
if [ -e "$readline/lib/libhistory.so" ]; then
  history_libraries+=(-lhistory)
fi
cc -o /tmp/history_position_probe /tmp/history_position_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,--no-as-needed -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" \
  "${history_libraries[@]}"
# The probe has to link the pinned release, not the image's
# library, or the check repeats an observation made elsewhere.
# The loader's report has to name the pinned prefix for the
# libraries that carry the history code, and to name nothing else
# for them either, so a call answered by the image's history
# library stops the job.
loader_report=$(env -u SHELLOPTS ldd /tmp/history_position_probe)
echo "$loader_report"
history_libraries_in_report=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [ -z "$history_libraries_in_report" ]; then
  echo "the position probe loaded no readline or history library" >&2
  exit 1
fi
if printf '%s\n' "$history_libraries_in_report" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the position probe loaded a readline or history library outside the pinned prefix" >&2
  exit 1
fi
# The rules the rows record: the entries are numbered from one, so
# position 0 holds no entry and position 1 holds the first, and the
# two integers of history_search_pos are read as the direction
# first and the position second, with the position included in
# the search.
/tmp/history_position_probe | tee /tmp/history_position.out
grep -qx 'get_zero: (null)' /tmp/history_position.out
grep -qx 'get_one: alpha' /tmp/history_position.out
grep -qx 'get_two: beta' /tmp/history_position.out
grep -qx 'backwards_from_first: -1' /tmp/history_position.out
grep -qx 'forwards_from_first: 2' /tmp/history_position.out
grep -qx 'from_first: 0' /tmp/history_position.out
grep -qx 'from_second: 2' /tmp/history_position.out
# Run each append fixture in its own process so prior navigation
# cannot affect the position being measured. These outputs are
# retained for exact GNU 8.3 review; Rust expectations live in the
# History unit test and are not used to assert GNU's result here.
/tmp/history_position_probe middle | tee /tmp/history_position_append.out
/tmp/history_position_probe end | tee -a /tmp/history_position_append.out
/tmp/history_position_probe init | tee -a /tmp/history_position_append.out
# The stifled fixtures are asserted independently of the Rust tests.
# Each process starts fresh; the retained artifact includes both
# the pre-eviction list and the resulting numeric position.
for fixture in stifle0 stifle1 stifle1-end stifle2-seq stifle2-0 stifle2-1 stifle2-2; do
  /tmp/history_position_probe "$fixture" | tee -a /tmp/history_position_append.out
done
grep '^stifle' /tmp/history_position_append.out > /tmp/history_position_stifled.out
cat > /tmp/history_position_stifled.expected <<'EXPECTED'
stifle0 alpha: length=0 position=0 first=(null) second=(null) current=(null)
stifle0 beta: length=0 position=0 first=(null) second=(null) current=(null)
stifle0 previous: position=0 entry=(null)
stifle1 alpha: length=1 position=0 first=alpha second=(null) current=alpha
stifle1 beta: length=1 position=0 first=beta second=(null) current=beta
stifle1 previous: position=0 entry=(null)
stifle1-end before: length=1 position=1 first=gamma second=(null) current=(null)
stifle1-end after: length=1 position=1 first=delta second=(null) current=(null)
stifle1-end previous: position=0 entry=delta
stifle2-seq alpha: length=1 position=0 first=alpha second=(null) current=alpha
stifle2-seq beta: length=2 position=0 first=alpha second=beta current=alpha
stifle2-seq gamma: length=2 position=0 first=beta second=gamma current=beta
stifle2-seq previous: position=0 entry=(null)
stifle2-0 before: length=2 position=0 first=beta second=gamma current=beta
stifle2-0 after: length=2 position=0 first=gamma second=delta current=gamma
stifle2-0 previous: position=0 entry=(null)
stifle2-1 before: length=2 position=1 first=beta second=gamma current=gamma
stifle2-1 after: length=2 position=1 first=gamma second=delta current=delta
stifle2-1 previous: position=0 entry=gamma
stifle2-2 before: length=2 position=2 first=beta second=gamma current=(null)
stifle2-2 after: length=2 position=2 first=gamma second=delta current=(null)
stifle2-2 previous: position=1 entry=delta
EXPECTED
diff -u /tmp/history_position_stifled.expected /tmp/history_position_stifled.out
# Never navigate GNU history with an offset beyond its length.
for args in '0 1' '1 3' '2 3' '4 1'; do
  /tmp/history_position_probe preserve $args | tee -a /tmp/history_position_append.out
done
grep '^preserve' /tmp/history_position_append.out > /tmp/history_position_preserved.out
cat > /tmp/history_position_preserved.expected <<'EXPECTED'
preserve stifle: length=0 position=1 first=(null) second=(null) current=(null)
preserve state: offset=1 length=0
preserve restored: offset=1 length=0
preserve append: length=0 position=1 first=(null) second=(null) current=(null)
preserve stifle: length=1 position=3 first=gamma second=(null) current=(null)
preserve state: offset=3 length=1
preserve restored: offset=3 length=1
preserve append: length=1 position=3 first=delta second=(null) current=(null)
preserve stifle: length=2 position=3 first=beta second=gamma current=(null)
preserve state: offset=3 length=2
preserve restored: offset=3 length=2
preserve append: length=2 position=3 first=gamma second=delta current=(null)
preserve stifle: length=3 position=1 first=alpha second=beta current=beta
preserve state: offset=1 length=3
preserve restored: offset=1 length=3
preserve append: length=4 position=1 first=alpha second=beta current=beta
EXPECTED
diff -u /tmp/history_position_preserved.expected /tmp/history_position_preserved.out
# A fresh process for each removal; never call current_history beyond the end.
{
  for pos in 0 1 2 3 4; do
    for index in 0 1 2 3; do
      /tmp/history_position_probe remove "$pos" "$index" 0
    done
  done
  for args in '1 0' '2 0' '4 0' '2 1'; do
    /tmp/history_position_probe remove $args 1
  done
} | tee /tmp/history_position_remove.out
diff -u .github/scripts/history-position-remove.expected /tmp/history_position_remove.out
# Fresh processes for selected replacements, including invalid indexes and
# stifled beyond-end offsets; current_history is guarded by length.
{
  for pos in 0 1 2 4; do
    for index in 0 1 3 4; do
      /tmp/history_position_probe replace "$pos" "$index" 0
    done
  done
  for pos in 1 2 4; do
    for index in 0 1 2; do
      /tmp/history_position_probe replace "$pos" "$index" 1
    done
  done
} | tee /tmp/history_position_replace.out
diff -u .github/scripts/history-position-replace.expected /tmp/history_position_replace.out
# Each unstifle case starts fresh; current_history is guarded by length.
{
  for pos in 0 2 4; do
    /tmp/history_position_probe unstifle 0 "$pos"
  done
  for pos in 0 1 2 3 4; do
    /tmp/history_position_probe unstifle 2 "$pos"
  done
} | tee /tmp/history_position_unstifle.out
diff -u .github/scripts/history-position-unstifle.expected /tmp/history_position_unstifle.out
# Fresh processes; do not navigate or query current_history after clear.
{
  for pos in 0 1 2 3 4; do
    /tmp/history_position_probe clear -1 "$pos"
  done
  for pos in 1 4; do
    /tmp/history_position_probe clear 2 "$pos"
  done
  /tmp/history_position_probe clear 0 4
} | tee /tmp/history_position_clear.out
diff -u .github/scripts/history-position-clear.expected /tmp/history_position_clear.out
# Fresh processes for end and invalid targets; current_history is
# called only when the resulting position is below the length.
{
  for pos in 0 1 2 3; do
    /tmp/history_position_probe set-pos 3 "$pos" 3
    /tmp/history_position_probe set-pos 3 "$pos" 4
  done
  /tmp/history_position_probe set-pos 0 0 0
  /tmp/history_position_probe set-pos 0 0 1
} | tee /tmp/history_position_set_pos.out
diff -u .github/scripts/history-position-set-pos.expected /tmp/history_position_set_pos.out
# Each call starts in a fresh A/B/C history at or before the end.
# Do not query current_history or navigate from beyond-end offsets.
{
  for direction in previous next; do
    for pos in 0 1 2 3; do
      /tmp/history_position_probe navigate "$direction" "$pos"
    done
  done
} | tee /tmp/history_position_navigation.out
diff -u .github/scripts/history-position-navigation.expected /tmp/history_position_navigation.out
# Search from explicit and invalid positions while the cursor is in range.
/tmp/history_position_probe search-pos | tee /tmp/history_position_search_pos.out
diff -u .github/scripts/history-position-search-pos.expected /tmp/history_position_search_pos.out
