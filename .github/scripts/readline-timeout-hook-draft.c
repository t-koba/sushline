/* Read-deadline timeout hook: draft visibility, hook edit, NULL return. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static const char *buf(void) {
    return rl_line_buffer ? rl_line_buffer : "(null)";
}

static int on_timeout(void) {
    int point_before = rl_point;
    char line_before[32];
    snprintf(line_before, sizeof line_before, "%s", buf());
    int ins = rl_insert_text("!");
    fprintf(stderr, "[timeout-hook line=%s point=%d ins=%d line2=%s point2=%d]",
            line_before, point_before, ins, buf(), rl_point);
    rl_timeout_event_hook = NULL;
    return 0;
}

static int on_next_pre_input(void) {
    fprintf(stderr, "[next line=%s point=%d]", buf(), rl_point);
    rl_pre_input_hook = NULL;
    return 0;
}

int main(int argc, char **argv) {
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
    char *line = readline("t> ");
    if (line) {
        fprintf(stderr, "[result1=nonnull %s]", line);
        free(line);
        return EXIT_FAILURE;
    }
    fputs("[result1=null]", stderr);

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
