/* Compact history_multiline_entries contract: leading vs late stamps. */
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

/* "generated" for a current-time record the library assigned on read, else raw hex. */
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

static int join(char *buffer, size_t size, const char *name) {
    if (snprintf(buffer, size, "%s/%s", workdir, name) >= (int)size)
        return -1;
    return 0;
}

/* Fail-closed counter/length check; prints the exact contract line. */
static int check_case(const char *stage, int want_ml, int want_len) {
    if (history_multiline_entries != want_ml || history_length != want_len) {
        fprintf(stderr, "[fail %s ml=%d len=%d]\n", stage, history_multiline_entries, history_length);
        return -1;
    }
    fprintf(stderr, "[%s ml=%d len=%d]\n", stage, want_ml, want_len);
    return 0;
}

/* Fail-closed entry check: exact line bytes and timestamp class. */
static int check_entry(const char *stage, int index, const char *want_hex, const char *want_ts) {
    static char hex[8192];
    HIST_ENTRY **list = history_list();
    if (index < 0 || index >= history_length || list == NULL || list[index] == NULL) {
        fprintf(stderr, "[fail %s entry %d missing]\n", stage, index);
        return -1;
    }
    size_t at = 0;
    for (const unsigned char *p = (const unsigned char *)list[index]->line;
         *p && at + 2 < sizeof(hex); p++)
        at += (size_t)snprintf(hex + at, sizeof(hex) - at, "%02x", (unsigned int)*p);
    hex[at] = '\0';
    const char *got_ts = classify(list[index]->timestamp);
    if (strcmp(hex, want_hex) != 0 || strcmp(got_ts, want_ts) != 0) {
        fprintf(stderr, "[fail %s entry %d]\n", stage, index);
        return -1;
    }
    fprintf(stderr, "[entry %s %d line=%s ts=%s]\n", stage, index, hex, got_ts);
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

    char lead[4096], late[4096];
    if (join(lead, sizeof(lead), "lead") || join(late, sizeof(late), "late"))
        return EXIT_FAILURE;

    using_history();
    start_time = (long)time(NULL);

    /* T1: leading stamp with wt=1 from 0 flips once and joins. */
    clear_history();
    history_multiline_entries = 0;
    history_write_timestamps = 1;
    history_comment_char = '#';
    if (read_history(lead))
        return EXIT_FAILURE;
    if (check_case("T1", 1, 1) || check_entry("T1", 0, "780a79", "23313233"))
        return EXIT_FAILURE;

    /* T2: leading stamp with wt=1 from -1 lands on 0 with separate lines. */
    clear_history();
    history_multiline_entries = -1;
    history_write_timestamps = 1;
    history_comment_char = '#';
    if (read_history(lead))
        return EXIT_FAILURE;
    if (check_case("T2", 0, 2) || check_entry("T2", 0, "78", "23313233") ||
        check_entry("T2", 1, "79", "generated"))
        return EXIT_FAILURE;

    /* T3: leading stamp with wt=0 leaves a set counter unchanged and joined. */
    clear_history();
    history_multiline_entries = 1;
    history_write_timestamps = 0;
    history_comment_char = '#';
    if (read_history(lead))
        return EXIT_FAILURE;
    if (check_case("T3", 1, 1) || check_entry("T3", 0, "780a79", "23313233"))
        return EXIT_FAILURE;

    /* T4: late stamp with wt=1 and a set counter never flips, stays joined. */
    clear_history();
    history_multiline_entries = 1;
    history_write_timestamps = 1;
    history_comment_char = '#';
    if (read_history(late))
        return EXIT_FAILURE;
    if (check_case("T4", 1, 2) || check_entry("T4", 0, "780a7a", "generated") ||
        check_entry("T4", 1, "790a77", "23313233"))
        return EXIT_FAILURE;

    fputs("[done]\n", stderr);
    return EXIT_SUCCESS;
}
