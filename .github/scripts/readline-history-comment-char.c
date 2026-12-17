/* Compact history_comment_char contract: stamped round-trips and add-time stamps. */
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

/* "generated" for a current-time record the library assigned, else raw hex. */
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

/* Fail-closed exact byte comparison of a write. */
static int check_exact(const char *stage, const char *path, const char *want, size_t want_len) {
    char got[8192];
    size_t count = 0;
    if (slurp(stage, path, got, sizeof(got), &count))
        return -1;
    if (count != want_len || memcmp(got, want, want_len) != 0) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file %s match=1 bytes=%zu]\n", stage, count);
    return 0;
}

/* Shared validator: one marker record in [lo,hi] plus the command. */
static int check_add_write(const char *stage, const char *path, int marker, const char *command, long lo,
                           long hi) {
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
    fprintf(stderr, "[file %s shape=add-preserved marker=%d stamps=1 commands=%s]\n", stage, marker,
            command);
    return 0;
}

/* Fail-closed creation-time bracket on the resident entry. */
static int check_add_time(const char *stage, long lo, long hi) {
    HIST_ENTRY **list = history_list();
    if (history_length != 1 || list == NULL || list[0] == NULL) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    long value = (long)history_get_time(list[0]);
    if (value < lo || value > hi) {
        fprintf(stderr, "[fail %s shape]\n", stage);
        return -1;
    }
    fprintf(stderr, "[time %s bracket-ok=1]\n", stage);
    return 0;
}

/* A second write must repeat the first byte-for-byte. */
static int check_same(const char *stage, const char *first, const char *second) {
    char a[8192], b[8192];
    size_t na = 0, nb = 0;
    if (slurp(stage, first, a, sizeof(a), &na) || slurp(stage, second, b, sizeof(b), &nb))
        return -1;
    if (na != nb || memcmp(a, b, na)) {
        fprintf(stderr, "[fail %s changed]\n", stage);
        return -1;
    }
    fprintf(stderr, "[file %s match-same=1 bytes=%zu]\n", stage, na);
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

    char bang[4096], stamped[4096], plain[4096], out[4096], out2[4096];
    if (join(bang, sizeof(bang), "bang") || join(stamped, sizeof(stamped), "stamped") ||
        join(plain, sizeof(plain), "plain") || join(out, sizeof(out), "out") ||
        join(out2, sizeof(out2), "out2"))
        return EXIT_FAILURE;

    using_history();
    start_time = (long)time(NULL);

    /* C1: '!' read of a '!'-stamped file regenerates the '!' record verbatim. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    if (read_history(bang))
        return EXIT_FAILURE;
    if (check_case("C1", 1, 1) ||
        check_entry("C1", 0, "62616e672d656e747279", "2131373030303030303030"))
        return EXIT_FAILURE;
    history_write_timestamps = 1;
    history_comment_char = '!';
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_exact("C1", out, "!1700000000\nbang-entry\n", 23))
        return EXIT_FAILURE;

    /* C2: comment 0 detects '#' like '#'; the stored stamps round-trip. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = 0;
    history_write_timestamps = 1;
    if (read_history(stamped))
        return EXIT_FAILURE;
    if (check_case("C2", 1, 2) ||
        check_entry("C2", 0, "636d642d6f6e65", "2331373030303030303030") ||
        check_entry("C2", 1, "636d642d74776f", "2331373030303030303031"))
        return EXIT_FAILURE;
    history_write_timestamps = 1;
    history_comment_char = 0;
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_exact("C2", out, "#1700000000\ncmd-one\n#1700000001\ncmd-two\n", 40))
        return EXIT_FAILURE;

    /* C3: add under '!' stamps at creation; two '#' writes repeat that record. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = '!';
    history_write_timestamps = 1;
    long lo = (long)time(NULL);
    add_history("abc");
    long hi = (long)time(NULL);
    if (check_case("C3", 0, 1) || check_entry("C3", 0, "616263", "generated"))
        return EXIT_FAILURE;
    if (check_add_time("C3", lo, hi))
        return EXIT_FAILURE;
    history_comment_char = '#';
    history_write_timestamps = 1;
    if (write_history(out))
        return EXIT_FAILURE;
    if (check_add_write("C3", out, '!', "abc", lo, hi))
        return EXIT_FAILURE;
    /* The first write already proves the record shape, so byte-identity of the
       second write transitively proves it equals the same stored record. */
    HIST_ENTRY **pinned = history_list();
    if (history_length != 1 || pinned == NULL || pinned[0] == NULL)
        return EXIT_FAILURE;
    char *saved = pinned[0]->timestamp != NULL ? strdup(pinned[0]->timestamp) : NULL;
    long saved_time = (long)history_get_time(pinned[0]);
    if (saved == NULL)
        return EXIT_FAILURE;
    if (write_history(out2))
        return EXIT_FAILURE;
    if (check_same("C3", out, out2))
        return EXIT_FAILURE;
    HIST_ENTRY **again = history_list();
    if (history_length != 1 || again == NULL || again[0] == NULL ||
        again[0]->timestamp == NULL || strcmp(again[0]->timestamp, saved) != 0 ||
        (long)history_get_time(again[0]) != saved_time) {
        fprintf(stderr, "[fail C3 stable]\n");
        return EXIT_FAILURE;
    }
    fprintf(stderr, "[ts C3 stable=1]\n");
    free(saved);

    /* C4: under a full cap, loading stamps the imported entry, not residents. */
    clear_history();
    history_multiline_entries = 0;
    history_comment_char = 0;
    history_write_timestamps = 0;
    stifle_history(2);
    add_history("old");
    add_history("survivor");
    history_comment_char = '!';
    if (read_history(plain))
        return EXIT_FAILURE;
    if (check_case("C4", 0, 2) || check_entry("C4", 0, "7375727669766f72", "none") ||
        check_entry("C4", 1, "6e65772d656e747279", "generated"))
        return EXIT_FAILURE;

    fputs("[done]\n", stderr);
    return EXIT_SUCCESS;
}
