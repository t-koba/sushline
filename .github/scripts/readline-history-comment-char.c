/* history_comment_char across plain, stamped, and mismatched reads, timestamped writes, appends, and add-time stamps. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <readline/readline.h>
#include <readline/history.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static const char *workdir;
static long start_time;

static void show(const char *stage) {
    fprintf(stderr, "[%s ml=%d wt=%d cc=%d len=%d]\n", stage,
            history_multiline_entries, history_write_timestamps,
            history_comment_char, history_length);
}

static void report(const char *stage, int status) {
    fprintf(stderr, "[%s status=%d]\n", stage, status);
    show(stage);
}

/* Classify a stored timestamp record: "none" without a record, "generated"
   for a current-time record the library assigned on read or add, else the raw hex.
   The marker byte varies with history_comment_char, so any leading marker
   with in-range digits counts as generated. */
static const char *classify(const char *stamp) {
    static char hex[4096];
    if (stamp == NULL || *stamp == '\0')
        return "none";
    if (stamp[0] != '\0' && stamp[1] != '\0') {
        char *end = NULL;
        long value = strtol(stamp + 1, &end, 10);
        if (end != stamp + 1 && *end == '\0' && value >= start_time && value <= (long)time(NULL))
            return "generated";
    }
    size_t at = 0;
    for (const unsigned char *p = (const unsigned char *)stamp; *p && at + 2 < sizeof(hex); p++)
        at += (size_t)snprintf(hex + at, sizeof(hex) - at, "%02x", (unsigned int)*p);
    hex[at] = '\0';
    return hex;
}

static void print_line_hex(const char *line) {
    if (line)
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
}

static void entries(const char *tag, int with_stamps) {
    HIST_ENTRY **list = history_list();
    for (int i = 0; i < history_length; i++) {
        fprintf(stderr, "[entry %s %d line=", tag, i);
        print_line_hex(list[i]->line);
        if (with_stamps)
            fprintf(stderr, " ts=%s", classify(list[i]->timestamp));
        fprintf(stderr, "]\n");
    }
}

static int join(char *buffer, size_t size, const char *name) {
    if (snprintf(buffer, size, "%s/%s", workdir, name) >= (int)size)
        return -1;
    return 0;
}

static int slurp(const char *stage, const char *path, char *got, size_t size, size_t *count) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        fprintf(stderr, "[fail %s missing]\n", stage);
        return -1;
    }
    *count = fread(got, 1, size - 1, file);
    int error = ferror(file);
    fclose(file);
    if (error) {
        fprintf(stderr, "[fail %s unreadable]\n", stage);
        return -1;
    }
    got[*count] = '\0';
    return 0;
}

/* Validate a write of two generated records around the two plain commands. */
static int check_generated_write(const char *stage, const char *path, int marker) {
    char got[8192];
    size_t count = 0;
    if (slurp(stage, path, got, sizeof(got), &count))
        return -1;
    int terminated = count > 0 && got[count - 1] == '\n';
    char *lines[5];
    int nlines = 0;
    for (char *save = NULL, *line = strtok_r(got, "\n", &save); line && nlines < 5;
         line = strtok_r(NULL, "\n", &save))
        lines[nlines++] = line;
    long now = (long)time(NULL);
    int ok = terminated && nlines == 4 && strcmp(lines[1], "alpha") == 0 &&
             strcmp(lines[3], "beta") == 0;
    long stamps[2] = {0, 0};
    for (int i = 0; ok && i < 4; i += 2) {
        char *end = NULL;
        ok = lines[i][0] == marker && lines[i][1] != '\0';
        if (ok)
            stamps[i / 2] = strtol(lines[i] + 1, &end, 10);
        ok = ok && end != lines[i] + 1 && *end == '\0' && stamps[i / 2] >= start_time &&
             stamps[i / 2] <= now;
    }
    if (!ok || count >= sizeof(got) - 1) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s shape=generated marker=%d stamps=2 commands=alpha,beta]\n",
            stage, marker);
    return 0;
}

/* Validate a write of four generated records around the mismatched content:
   the two '#' lines become content under '!' with generated '!' records. */
static int check_generated_mismatch(const char *stage, const char *path, int marker) {
    char got[8192];
    size_t count = 0;
    if (slurp(stage, path, got, sizeof(got), &count))
        return -1;
    int terminated = count > 0 && got[count - 1] == '\n';
    char *lines[9];
    int nlines = 0;
    for (char *save = NULL, *line = strtok_r(got, "\n", &save); line && nlines < 9;
         line = strtok_r(NULL, "\n", &save))
        lines[nlines++] = line;
    static const char *want[4] = {"#1700000000", "cmd-one", "#1700000001", "cmd-two"};
    long now = (long)time(NULL);
    int ok = terminated && nlines == 8;
    for (int i = 0; ok && i < 4; i++) {
        char *end = NULL;
        long stamp = 0;
        ok = lines[2 * i][0] == marker && lines[2 * i][1] != '\0';
        if (ok)
            stamp = strtol(lines[2 * i] + 1, &end, 10);
        ok = ok && end != lines[2 * i] + 1 && *(end) == '\0' && stamp >= start_time &&
             stamp <= now && strcmp(lines[2 * i + 1], want[i]) == 0;
    }
    if (!ok || count >= sizeof(got) - 1) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s shape=generated-mismatch marker=%d stamps=4]\n", stage, marker);
    return 0;
}

/* Validate a single generated append record around one added command. */
static int check_generated_append(const char *stage, const char *path, int marker, const char *command) {
    char got[8192];
    size_t count = 0;
    if (slurp(stage, path, got, sizeof(got), &count))
        return -1;
    int terminated = count > 0 && got[count - 1] == '\n';
    char *lines[3];
    int nlines = 0;
    for (char *save = NULL, *line = strtok_r(got, "\n", &save); line && nlines < 3;
         line = strtok_r(NULL, "\n", &save))
        lines[nlines++] = line;
    long now = (long)time(NULL);
    int ok = terminated && nlines == 2 && strcmp(lines[1], command) == 0 &&
             lines[0][0] == marker && lines[0][1] != '\0';
    if (ok) {
        char *end = NULL;
        long stamp = strtol(lines[0] + 1, &end, 10);
        ok = end != lines[0] + 1 && *end == '\0' && stamp >= start_time && stamp <= now;
    }
    if (!ok || count >= sizeof(got) - 1) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s shape=generated marker=%d stamps=1 commands=%s]\n",
            stage, marker, command);
    return 0;
}

/* Validate a single add_history write: marker record in [lo,hi] plus the command. */
static int check_add_write(const char *stage, const char *path, int marker, const char *command, long lo, long hi) {
    char got[8192];
    size_t count = 0;
    if (slurp(stage, path, got, sizeof(got), &count))
        return -1;
    int terminated = count > 0 && got[count - 1] == '\n';
    char *lines[3];
    int nlines = 0;
    for (char *save = NULL, *line = strtok_r(got, "\n", &save); line && nlines < 3;
         line = strtok_r(NULL, "\n", &save))
        lines[nlines++] = line;
    int ok = terminated && nlines == 2 && strcmp(lines[1], command) == 0 &&
             lines[0][0] == marker && lines[0][1] != '\0';
    long stamp = 0;
    if (ok) {
        char *end = NULL;
        stamp = strtol(lines[0] + 1, &end, 10);
        ok = end != lines[0] + 1 && *end == '\0' && stamp >= lo && stamp <= hi;
    }
    if (!ok || count >= sizeof(got) - 1) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s shape=add-preserved marker=%d stamps=1 commands=%s]\n",
            stage, marker, command);
    return 0;
}

/* Validate a single add_history append: marker record in [lo,hi] plus the command. */
static int check_add_append(const char *stage, const char *path, int marker, const char *command, long lo, long hi) {
    char got[8192];
    size_t count = 0;
    if (slurp(stage, path, got, sizeof(got), &count))
        return -1;
    int terminated = count > 0 && got[count - 1] == '\n';
    char *lines[3];
    int nlines = 0;
    for (char *save = NULL, *line = strtok_r(got, "\n", &save); line && nlines < 3;
         line = strtok_r(NULL, "\n", &save))
        lines[nlines++] = line;
    int ok = terminated && nlines == 2 && strcmp(lines[1], command) == 0 &&
             lines[0][0] == marker && lines[0][1] != '\0';
    long stamp = 0;
    if (ok) {
        char *end = NULL;
        stamp = strtol(lines[0] + 1, &end, 10);
        ok = end != lines[0] + 1 && *end == '\0' && stamp >= lo && stamp <= hi;
    }
    if (!ok || count >= sizeof(got) - 1) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s shape=add-append marker=%d stamps=1 commands=%s]\n",
            stage, marker, command);
    return 0;
}

/* Validate history_get_time for the newest entry against the creation window. */
static int check_add_time(const char *stage, long lo, long hi) {
    HIST_ENTRY **list = history_list();
    if (history_length < 1 || list == NULL) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    long value = (long)history_get_time(list[history_length - 1]);
    if (value < lo || value > hi) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[time stage=%s bracket-ok=1]\n", stage);
    return 0;
}

/* A second write after switching history_comment_char must re-emit the
   stored timestamp strings verbatim, so both files compare byte-for-byte. */
static int check_same(const char *stage, const char *first, const char *second) {
    char a[8192], b[8192];
    size_t na = 0, nb = 0;
    if (slurp(stage, first, a, sizeof(a), &na) || slurp(stage, second, b, sizeof(b), &nb))
        return -1;
    if (na != nb || memcmp(a, b, na)) {
        fprintf(stderr, "[fail %s changed]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s match-same=1 bytes=%zu]\n", stage, na);
    return 0;
}

static int dump_hex(const char *stage, const char *path) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        fprintf(stderr, "[fail %s missing]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s hex=", stage);
    int c;
    while ((c = fgetc(file)) != EOF)
        fprintf(stderr, "%02x", c);
    fprintf(stderr, "]\n");
    int error = ferror(file);
    fclose(file);
    if (error) {
        fprintf(stderr, "[fail %s unreadable]\n", stage);
        return -1;
    }
    return 0;
}

int main(int argc, char **argv) {
    Dl_info library;
    if (argc != 3 || rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)read_history, &library))
        return EXIT_FAILURE;
    char *path = realpath(library.dli_fname, NULL);
    if (!path || strcmp(path, argv[1]))
        return EXIT_FAILURE;
    free(path);
    workdir = argv[2];

    char plain[4096], stamped[4096], bang[4096], out[4096], out2[4096], app[4096];
    if (join(plain, sizeof(plain), "plain") || join(stamped, sizeof(stamped), "stamped") ||
        join(bang, sizeof(bang), "bang") || join(out, sizeof(out), "out") ||
        join(out2, sizeof(out2), "out2") || join(app, sizeof(app), "app"))
        return EXIT_FAILURE;

    using_history();
    start_time = (long)time(NULL);
    show("init");
    history_comment_char = '#';

    /* W1: plain read with '#' writes '#' generated records, wt=0 writes lines. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '#';
    history_write_timestamps = 1;
    show("w1-before");
    if (read_history(plain))
        return EXIT_FAILURE;
    report("w1-read", 0);
    entries("w1", 1);
    history_write_timestamps = 1;
    history_comment_char = '#';
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_generated_write("w1-wt1", out, '#'))
        return EXIT_FAILURE;
    report("w1-write1", 0);
    history_write_timestamps = 0;
    if (write_history(out2))
        return EXIT_FAILURE;
    if (dump_hex("w1-wt0", out2))
        return EXIT_FAILURE;
    report("w1-write0", 0);

    /* W2: plain read with '!' writes '!' generated records, wt=0 writes lines. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("w2-before");
    if (read_history(plain))
        return EXIT_FAILURE;
    report("w2-read", 0);
    entries("w2", 1);
    history_write_timestamps = 1;
    history_comment_char = '!';
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_generated_write("w2-wt1", out, '!'))
        return EXIT_FAILURE;
    report("w2-write1", 0);
    history_write_timestamps = 0;
    if (write_history(out2))
        return EXIT_FAILURE;
    if (dump_hex("w2-wt0", out2))
        return EXIT_FAILURE;
    report("w2-write0", 0);

    /* W3: plain read with 0 assigns no timestamps, so even wt=1 writes lines. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = 0;
    history_write_timestamps = 1;
    show("w3-before");
    if (read_history(plain))
        return EXIT_FAILURE;
    report("w3-read", 0);
    entries("w3", 1);
    history_write_timestamps = 1;
    history_comment_char = 0;
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("w3-wt1", out))
        return EXIT_FAILURE;
    report("w3-write1", 0);
    history_write_timestamps = 0;
    if (write_history(out2))
        return EXIT_FAILURE;
    if (dump_hex("w3-wt0", out2))
        return EXIT_FAILURE;
    report("w3-write0", 0);

    /* B: matching '#' stamped records round-trip byte-for-byte under any later cc. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '#';
    history_write_timestamps = 1;
    show("b-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("b-read", 0);
    entries("b", 1);
    history_write_timestamps = 1;
    history_comment_char = '#';
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("b-wt1", out))
        return EXIT_FAILURE;
    report("b-write1", 0);
    history_comment_char = '!';
    if (write_history(out2))
        return EXIT_FAILURE;
    if (check_same("b-preserved", out, out2))
        return EXIT_FAILURE;
    report("b-write1b", 0);
    history_comment_char = '#';
    history_write_timestamps = 0;
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("b-wt0", out))
        return EXIT_FAILURE;
    report("b-write0", 0);

    /* G: matching '!' stamped records round-trip byte-for-byte. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("g-before");
    if (read_history(bang))
        return EXIT_FAILURE;
    report("g-read", 0);
    entries("g", 1);
    history_write_timestamps = 1;
    history_comment_char = '!';
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("g-wt1", out))
        return EXIT_FAILURE;
    report("g-write1", 0);
    history_write_timestamps = 0;
    if (write_history(out2))
        return EXIT_FAILURE;
    if (dump_hex("g-wt0", out2))
        return EXIT_FAILURE;
    report("g-write0", 0);

    /* C: mismatched '#' lines become content with generated '!' records that
       survive a later cc switch verbatim; wt=0 leaves the four raw lines. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("c-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("c-read", 0);
    entries("c", 1);
    history_write_timestamps = 1;
    history_comment_char = '!';
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_generated_mismatch("c-wt1", out, '!'))
        return EXIT_FAILURE;
    report("c-write1", 0);
    history_comment_char = '#';
    if (write_history(out2))
        return EXIT_FAILURE;
    if (check_same("c-preserved", out, out2))
        return EXIT_FAILURE;
    report("c-write1b", 0);
    history_write_timestamps = 0;
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("c-wt0", out))
        return EXIT_FAILURE;
    report("c-write0", 0);

    /* E: cc=0 detects '#' stamps like '#', and writes them back as '#'. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = 0;
    history_write_timestamps = 1;
    show("e-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("e-read", 0);
    entries("e", 1);
    history_write_timestamps = 1;
    history_comment_char = 0;
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("e-wt1", out))
        return EXIT_FAILURE;
    report("e-write1", 0);
    history_write_timestamps = 0;
    if (write_history(out2))
        return EXIT_FAILURE;
    if (dump_hex("e-wt0", out2))
        return EXIT_FAILURE;
    report("e-write0", 0);

    /* F: append_history emits generated records under '!', lines under wt=0. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("f-before");
    add_history("append-one");
    show("f-added");
    entries("f", 1);
    FILE *seed = fopen(app, "w");
    if (!seed)
        return EXIT_FAILURE;
    fclose(seed);
    if (append_history(1, app))
        return EXIT_FAILURE;
    if (check_generated_append("f-append", app, '!', "append-one"))
        return EXIT_FAILURE;
    report("f-append1", 0);
    history_write_timestamps = 0;
    seed = fopen(app, "w");
    if (!seed)
        return EXIT_FAILURE;
    fclose(seed);
    if (append_history(1, app))
        return EXIT_FAILURE;
    if (dump_hex("f-append-wt0", app))
        return EXIT_FAILURE;
    report("f-append0", 0);

    /* A1: add under '!' with wt=1 stamps '!' at creation; a later '#' write
       preserves that stored marker verbatim. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("a1-before");
    long a1_lo = (long)time(NULL);
    add_history("abc");
    long a1_hi = (long)time(NULL);
    show("a1-added");
    entries("a1", 1);
    if (check_add_time("a1", a1_lo, a1_hi))
        return EXIT_FAILURE;
    history_comment_char = '#';
    history_write_timestamps = 1;
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_add_write("a1-wt1", out, '!', "abc", a1_lo, a1_hi))
        return EXIT_FAILURE;
    report("a1-write1", 0);

    /* A2: the creation stamp survives sleeps and repeats byte-for-byte
       across two later writes, so both stamps sit in the creation window. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("a2-before");
    long a2_lo = (long)time(NULL);
    add_history("abc");
    long a2_hi = (long)time(NULL);
    show("a2-added");
    entries("a2", 1);
    if (check_add_time("a2", a2_lo, a2_hi))
        return EXIT_FAILURE;
    usleep(1100000);
    history_write_timestamps = 1;
    history_comment_char = '!';
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_add_write("a2-wt1", out, '!', "abc", a2_lo, a2_hi))
        return EXIT_FAILURE;
    report("a2-write1", 0);
    usleep(1100000);
    if (write_history(out2))
        return EXIT_FAILURE;
    if (check_same("a2-preserved", out, out2))
        return EXIT_FAILURE;
    report("a2-write1b", 0);

    /* A3: add under '!' with wt=0 still stamps '!' at creation; enabling
       wt only reveals that stored record on write. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 0;
    show("a3-before");
    long a3_lo = (long)time(NULL);
    add_history("abc");
    long a3_hi = (long)time(NULL);
    show("a3-added");
    entries("a3", 1);
    if (check_add_time("a3", a3_lo, a3_hi))
        return EXIT_FAILURE;
    history_write_timestamps = 1;
    history_comment_char = '!';
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_add_write("a3-wt1", out, '!', "abc", a3_lo, a3_hi))
        return EXIT_FAILURE;
    report("a3-write1", 0);

    /* A4: add under '!' with wt=0, then switch to '#' for the write, still
       preserves the stored '!' marker. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 0;
    show("a4-before");
    long a4_lo = (long)time(NULL);
    add_history("abc");
    long a4_hi = (long)time(NULL);
    show("a4-added");
    entries("a4", 1);
    if (check_add_time("a4", a4_lo, a4_hi))
        return EXIT_FAILURE;
    history_comment_char = '#';
    history_write_timestamps = 1;
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_add_write("a4-wt1", out, '!', "abc", a4_lo, a4_hi))
        return EXIT_FAILURE;
    report("a4-write1", 0);

    /* A5: add with cc=0 stores no marker, so even wt=1 writes the bare line. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = 0;
    history_write_timestamps = 1;
    show("a5-before");
    long a5_lo = (long)time(NULL);
    add_history("abc");
    long a5_hi = (long)time(NULL);
    show("a5-added");
    entries("a5", 1);
    if (check_add_time("a5", a5_lo, a5_hi))
        return EXIT_FAILURE;
    history_write_timestamps = 1;
    history_comment_char = 0;
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("a5-wt1", out))
        return EXIT_FAILURE;
    report("a5-write1", 0);

    /* A6: add under '#' with wt=1 stamps '#'; a later '!' write after a
       sleep still preserves that stored '#' creation record. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '#';
    history_write_timestamps = 1;
    show("a6-before");
    long a6_lo = (long)time(NULL);
    add_history("abc");
    long a6_hi = (long)time(NULL);
    show("a6-added");
    entries("a6", 1);
    if (check_add_time("a6", a6_lo, a6_hi))
        return EXIT_FAILURE;
    usleep(1100000);
    history_comment_char = '!';
    history_write_timestamps = 1;
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_add_write("a6-wt1", out, '#', "abc", a6_lo, a6_hi))
        return EXIT_FAILURE;
    report("a6-write1", 0);

    /* A7: add under '!' then append after switching to '#': the append
       reuses the stored '!' creation record. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("a7-before");
    long a7_lo = (long)time(NULL);
    add_history("abc");
    long a7_hi = (long)time(NULL);
    show("a7-added");
    entries("a7", 1);
    if (check_add_time("a7", a7_lo, a7_hi))
        return EXIT_FAILURE;
    history_comment_char = '#';
    seed = fopen(app, "w");
    if (!seed)
        return EXIT_FAILURE;
    fclose(seed);
    if (append_history(1, app))
        return EXIT_FAILURE;
    if (check_add_append("a7-append", app, '!', "abc", a7_lo, a7_hi))
        return EXIT_FAILURE;
    report("a7-append1", 0);

    /* A8: add-time stamping table. A marker is stored iff cc != 0 at add,
       regardless of wt; history_get_time reports the creation seconds. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    show("a8b-before");
    long a8b_lo = (long)time(NULL);
    add_history("abc");
    long a8b_hi = (long)time(NULL);
    show("a8b-added");
    entries("a8b", 1);
    if (check_add_time("a8b", a8b_lo, a8b_hi))
        return EXIT_FAILURE;
    report("a8b-added-report", 0);
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '#';
    history_write_timestamps = 1;
    show("a8h-before");
    long a8h_lo = (long)time(NULL);
    add_history("abc");
    long a8h_hi = (long)time(NULL);
    show("a8h-added");
    entries("a8h", 1);
    if (check_add_time("a8h", a8h_lo, a8h_hi))
        return EXIT_FAILURE;
    report("a8h-added-report", 0);
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = 0;
    history_write_timestamps = 1;
    show("a8z-before");
    long a8z_lo = (long)time(NULL);
    add_history("abc");
    long a8z_hi = (long)time(NULL);
    show("a8z-added");
    entries("a8z", 1);
    if (check_add_time("a8z", a8z_lo, a8z_hi))
        return EXIT_FAILURE;
    report("a8z-added-report", 0);
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 0;
    show("a8w-before");
    long a8w_lo = (long)time(NULL);
    add_history("abc");
    long a8w_hi = (long)time(NULL);
    show("a8w-added");
    entries("a8w", 1);
    if (check_add_time("a8w", a8w_lo, a8w_hi))
        return EXIT_FAILURE;
    report("a8w-added-report", 0);

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
