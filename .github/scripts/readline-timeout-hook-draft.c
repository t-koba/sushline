/* Read-deadline timeout hook: draft visibility, hook edit, NULL return.
 *
 * Channel contract: readline's terminal stream (prompt, echo, redisplay)
 * goes to stdout, which the driver attaches to the PTY. All probe
 * diagnostics go to stderr, which the driver reads on a separate pipe, so
 * diagnostic text can never satisfy a terminal-stream assertion. stderr is
 * explicitly unbuffered so diagnostics stay ordered with the read.
 * Immediately after the first readline returns, the probe emits a fixed
 * return marker on rl_outstream (the PTY stream, flushed) before starting
 * the second readline, so the driver can order the hook redisplay against
 * the end of the first read on that single stream.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static struct timespec deadline_setup;

static long long elapsed_ms(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (long long)(now.tv_sec - deadline_setup.tv_sec) * 1000 +
           (now.tv_nsec - deadline_setup.tv_nsec) / 1000000;
}

static const char *buf(void) {
    return rl_line_buffer ? rl_line_buffer : "(null)";
}

static int on_timeout(void) {
    int point_before = rl_point;
    char line_before[32];
    snprintf(line_before, sizeof line_before, "%s", buf());
    int ins = rl_insert_text("!");
    fprintf(stderr, "[timeout-hook ms=%lld line=%s point=%d ins=%d line2=%s point2=%d]",
            elapsed_ms(), line_before, point_before, ins, buf(), rl_point);
    rl_timeout_event_hook = NULL;
    return 0;
}

static int on_next_pre_input(void) {
    fprintf(stderr, "[next line=%s point=%d]", buf(), rl_point);
    rl_pre_input_hook = NULL;
    return 0;
}

int main(int argc, char **argv) {
    setvbuf(stderr, NULL, _IONBF, 0);
    Dl_info library;
    if (argc != 2 || rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library))
        return EXIT_FAILURE;
    char *path = realpath(library.dli_fname, NULL);
    if (!path || strcmp(path, argv[1]))
        return EXIT_FAILURE;
    free(path);
    rl_initialize();

    rl_timeout_event_hook = on_timeout;
    rl_set_timeout(2, 0);
    clock_gettime(CLOCK_MONOTONIC, &deadline_setup);
    char *line = readline("t> ");
    if (line) {
        fprintf(stderr, "[result1=nonnull %s]", line);
        free(line);
        return EXIT_FAILURE;
    }
    fputs("[result1=null]", stderr);
    fputs("\r\n[returned]\r\n", rl_outstream);
    fflush(rl_outstream);

    rl_pre_input_hook = on_next_pre_input;
    line = readline("n> ");
    int ok = line && strcmp(line, "") == 0;
    fprintf(stderr, "[line2=%s]", line ? line : "(null)");
    free(line);
    if (!ok)
        return EXIT_FAILURE;

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
