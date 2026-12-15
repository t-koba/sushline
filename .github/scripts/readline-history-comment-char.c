/* history_comment_char across plain, stamped, and mismatched reads, timestamped writes, and appends. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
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
   for a current-time record the library assigned on read, else the raw hex.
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

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
