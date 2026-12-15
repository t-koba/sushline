/* history_multiline_entries across plain, timestamped, range, and marker reads, clears, and writes. */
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

    char plain[4096], stamped[4096], bang[4096], hash[4096], out[4096];
    if (join(plain, sizeof(plain), "plain") || join(stamped, sizeof(stamped), "stamped") ||
        join(bang, sizeof(bang), "bang") || join(hash, sizeof(hash), "hash") ||
        join(out, sizeof(out), "out"))
        return EXIT_FAILURE;

    using_history();
    start_time = (long)time(NULL);
    show("init");
    history_comment_char = '#';

    /* S1: plain file with timestamps enabled stays non-multiline. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    show("s1-before");
    if (read_history(plain))
        return EXIT_FAILURE;
    report("s1-read", 0);
    entries("s1", 1);

    /* S2: timestamped file with a continuation flips 0->1 and joins. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    show("s2-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("s2-read", 0);
    entries("s2", 1);

    /* S2b: with the flag set, a further plain read appends to the open entry. */
    show("s2b-before");
    if (read_history(plain))
        return EXIT_FAILURE;
    report("s2b-read", 0);
    entries("s2b", 1);

    /* S3: the same timestamped file without timestamps stays non-multiline. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 0;
    show("s3-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("s3-read", 0);
    entries("s3", 1);

    /* S4: an application-set flag joins a plain file. */
    clear_history();
    history_multiline_entries = 1;
    history_write_timestamps = 1;
    show("s4-before");
    if (read_history(plain))
        return EXIT_FAILURE;
    report("s4-read", 0);
    entries("s4", 1);

    /* S5: a timestamped flip survives clear_history. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    show("s5-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("s5-read", 0);
    entries("s5", 1);
    clear_history();
    show("s5-after-clear");

    /* S6: write_history preserves a manually cleared flag. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    show("s6-before");
    if (read_history(stamped))
        return EXIT_FAILURE;
    report("s6-read", 0);
    entries("s6", 1);
    history_multiline_entries = 0;
    show("s6-zeroed");
    if (write_history(out))
        return EXIT_FAILURE;
    if (dump_hex("s6-write", out))
        return EXIT_FAILURE;
    report("s6-write", 0);

    /* S7: a full range read of the timestamped file flips 0->1. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    show("s7-before");
    if (read_history_range(stamped, 0, 100))
        return EXIT_FAILURE;
    report("s7-read", 0);
    entries("s7", 1);

    /* S8: the comment marker selects the timestamp. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    history_comment_char = '!';
    show("s8a-before");
    if (read_history(bang))
        return EXIT_FAILURE;
    report("s8a-read", 0);
    entries("s8a", 1);

    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    history_comment_char = '!';
    show("s8b-before");
    if (read_history(hash))
        return EXIT_FAILURE;
    report("s8b-read", 0);
    entries("s8b", 1);

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
