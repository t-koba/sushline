/* history_file_version across plain, timestamped, and range reads, timestamped writes, and clears. */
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
    fprintf(stderr, "[%s version=%d wt=%d ml=%d len=%d]\n", stage,
            history_file_version, history_write_timestamps,
            history_multiline_entries, history_length);
}

static void report(const char *stage, int status) {
    fprintf(stderr, "[%s status=%d]\n", stage, status);
    show(stage);
}

/* Classify a stored timestamp record: "none" without a record, "generated"
   for a current-time record the library assigned on read, else the raw hex. */
static const char *classify(const char *stamp) {
    static char hex[4096];
    if (stamp == NULL || *stamp == '\0')
        return "none";
    if (stamp[0] == '#' && stamp[1] != '\0') {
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

/* Validate the write-after-plain-read output: two generated records bracketing
   the run around the two command lines. */
static int check_generated_write(const char *stage, const char *path) {
    char got[8192];
    FILE *file = fopen(path, "rb");
    if (!file) {
        fprintf(stderr, "[fail %s missing]\n", stage);
        return -1;
    }
    size_t count = fread(got, 1, sizeof(got) - 1, file);
    int error = ferror(file);
    fclose(file);
    if (error) {
        fprintf(stderr, "[fail %s unreadable]\n", stage);
        return -1;
    }
    got[count] = '\0';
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
        ok = lines[i][0] == '#' && lines[i][1] != '\0';
        if (ok)
            stamps[i / 2] = strtol(lines[i] + 1, &end, 10);
        ok = ok && end != lines[i] + 1 && *end == '\0' && stamps[i / 2] >= start_time &&
             stamps[i / 2] <= now;
    }
    if (!ok || count >= sizeof(got) - 1) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file stage=%s shape=generated marker=23 stamps=2 commands=alpha,beta]\n", stage);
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

    char plain[4096], stamped[4096], ranged[4096];
    char out_plain[4096], out_stamped[4096], out_plain_nowt[4096];
    if (join(plain, sizeof(plain), "plain") || join(stamped, sizeof(stamped), "stamped") ||
        join(ranged, sizeof(ranged), "ranged") || join(out_plain, sizeof(out_plain), "out-plain") ||
        join(out_stamped, sizeof(out_stamped), "out-stamped") ||
        join(out_plain_nowt, sizeof(out_plain_nowt), "out-stamped-nowt"))
        return EXIT_FAILURE;

    using_history();
    start_time = (long)time(NULL);
    show("init");
    history_comment_char = '#';

    if (read_history(plain))
        return EXIT_FAILURE;
    report("plain-read", 0);
    entries("plain", 1);

    history_write_timestamps = 1;
    if (write_history(out_plain))
        return EXIT_FAILURE;
    if (check_generated_write("plain-wt1", out_plain))
        return EXIT_FAILURE;
    report("plain-write", 0);

    clear_history();
    show("after-clear");

    if (read_history(stamped))
        return EXIT_FAILURE;
    report("stamped-read", 0);
    entries("stamped", 1);

    if (write_history(out_stamped))
        return EXIT_FAILURE;
    if (dump_hex("stamped-wt1", out_stamped))
        return EXIT_FAILURE;
    report("stamped-write1", 0);

    history_write_timestamps = 0;
    if (write_history(out_plain_nowt))
        return EXIT_FAILURE;
    if (dump_hex("stamped-wt0", out_plain_nowt))
        return EXIT_FAILURE;
    report("stamped-write0", 0);

    clear_history();
    show("after-clear2");

    /* Isolate the version-overwrite question from the separately pinned
       multiline carry-over: a timestamped read above enables multiline mode,
       which would rejoin the plain file below. */
    history_multiline_entries = 0;
    if (read_history(plain))
        return EXIT_FAILURE;
    report("plain-reread", 0);
    entries("plain2", 1);

    clear_history();
    if (read_history_range(ranged, 3, 9))
        return EXIT_FAILURE;
    report("range-read", 0);
    entries("range", 0);

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
