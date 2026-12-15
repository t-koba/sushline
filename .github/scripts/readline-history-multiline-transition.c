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

    /* M-series: strict multiline transition trigger/order matrix (appended;
       S1-S8b above untouched). ml0 in {-1,0,1}, wt in {0,1}, cc in {'#','!',0}.
       F1 plain; F2 leading-stamped (matching marker, cc=0 uses '#'); F3 late
       stamped (matching); F4 plain-first plus stamped (both marker variants);
       F5 stamped-only (both variants under cc=0). Reads: full read_history
       plus range (0,9) and (1,9) on F2. */
    {
        char m1[4096], m2h[4096], m2b[4096], m3h[4096], m3b[4096];
        char m4h[4096], m4b[4096], m5h[4096], m5b[4096];
        if (join(m1, sizeof(m1), "m1") || join(m2h, sizeof(m2h), "m2h") ||
            join(m2b, sizeof(m2b), "m2b") || join(m3h, sizeof(m3h), "m3h") ||
            join(m3b, sizeof(m3b), "m3b") || join(m4h, sizeof(m4h), "m4h") ||
            join(m4b, sizeof(m4b), "m4b") || join(m5h, sizeof(m5h), "m5h") ||
            join(m5b, sizeof(m5b), "m5b"))
            return EXIT_FAILURE;
        static const int m_ml[] = {-1, 0, 1};
        static const int m_wt[] = {0, 1};
        static const int m_cc[] = {'#', '!', 0};
        static const char *const m_ccname[] = {"H", "B", "Z"};
        for (int ci = 0; ci < 3; ci++) {
            for (int mi = 0; mi < 3; mi++) {
                for (int wi = 0; wi < 2; wi++) {
                    int ml0 = m_ml[mi], wt = m_wt[wi], cc = m_cc[ci];
                    const char *cn = m_ccname[ci];
                    const char *mltok = ml0 == -1 ? "N1" : (ml0 == 0 ? "0" : "1");
                    struct {
                        const char *path;
                        const char *file;
                        const char *read;
                        int from;
                        int to;
                        int range;
                    } cases[11];
                    int ncases = 0;
#define M_CASE(p, f, r, fr, t, rg) \
    do { \
        cases[ncases].path = (p); \
        cases[ncases].file = (f); \
        cases[ncases].read = (r); \
        cases[ncases].from = (fr); \
        cases[ncases].to = (t); \
        cases[ncases].range = (rg); \
        ncases++; \
    } while (0)
                    if (ci == 0) {
                        M_CASE(m1, "F1", "full", 0, 0, 0);
                        M_CASE(m2h, "F2", "full", 0, 0, 0);
                        M_CASE(m2h, "F2", "r09", 0, 9, 1);
                        M_CASE(m2h, "F2", "r19", 1, 9, 1);
                        M_CASE(m3h, "F3", "full", 0, 0, 0);
                        M_CASE(m4h, "F4H", "full", 0, 0, 0);
                        M_CASE(m4b, "F4B", "full", 0, 0, 0);
                        M_CASE(m5h, "F5", "full", 0, 0, 0);
                    } else if (ci == 1) {
                        M_CASE(m1, "F1", "full", 0, 0, 0);
                        M_CASE(m2b, "F2", "full", 0, 0, 0);
                        M_CASE(m2b, "F2", "r09", 0, 9, 1);
                        M_CASE(m2b, "F2", "r19", 1, 9, 1);
                        M_CASE(m3b, "F3", "full", 0, 0, 0);
                        M_CASE(m4b, "F4B", "full", 0, 0, 0);
                        M_CASE(m4h, "F4H", "full", 0, 0, 0);
                        M_CASE(m5b, "F5", "full", 0, 0, 0);
                    } else {
                        M_CASE(m1, "F1", "full", 0, 0, 0);
                        M_CASE(m2h, "F2", "full", 0, 0, 0);
                        M_CASE(m2h, "F2", "r09", 0, 9, 1);
                        M_CASE(m2h, "F2", "r19", 1, 9, 1);
                        M_CASE(m2b, "F2B", "full", 0, 0, 0);
                        M_CASE(m3h, "F3", "full", 0, 0, 0);
                        M_CASE(m3b, "F3B", "full", 0, 0, 0);
                        M_CASE(m4h, "F4H", "full", 0, 0, 0);
                        M_CASE(m4b, "F4B", "full", 0, 0, 0);
                        M_CASE(m5h, "F5H", "full", 0, 0, 0);
                        M_CASE(m5b, "F5B", "full", 0, 0, 0);
                    }
#undef M_CASE
                    for (int k = 0; k < ncases; k++) {
                        char id[96];
                        if (snprintf(id, sizeof(id), "m%s-%s-w%d-%s-%s", cn, mltok, wt,
                                     cases[k].file, cases[k].read) >= (int)sizeof(id))
                            return EXIT_FAILURE;
                        clear_history();
                        history_multiline_entries = ml0;
                        history_write_timestamps = wt;
                        history_comment_char = (char)cc;
                        int status = cases[k].range ?
                            read_history_range(cases[k].path, cases[k].from, cases[k].to) :
                            read_history(cases[k].path);
                        if (status)
                            return EXIT_FAILURE;
                        fprintf(stderr, "[%s ml0=%d wt=%d cc=%d file=%s read=%s ml=%d len=%d status=%d]\n",
                                id, ml0, wt, cc, cases[k].file, cases[k].read,
                                history_multiline_entries, history_length, status);
                        entries(id, 1);
                    }
                }
            }
        }
    }

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
