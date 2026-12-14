/* Blocking reads on a PTY. The driver delays input past each changed budget. */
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

static int change_timeout(int count, int key) {
    (void)count;
    if (key == 0x0f) {
        rl_set_timeout(1, 0);
        fputs("[set]", stderr);
    } else {
        rl_clear_timeout();
        fputs("[clear]", stderr);
    }
    return 0;
}

static int startup(void) {
    rl_set_timeout(1, 0);
    fputs("[startup]", stderr);
    return 0;
}

static void check_read(const char *prompt, int seconds) {
    struct timespec start, end;
    clock_gettime(CLOCK_MONOTONIC, &start);
    char *line = readline(prompt);
    clock_gettime(CLOCK_MONOTONIC, &end);
    double elapsed = end.tv_sec - start.tv_sec + (end.tv_nsec - start.tv_nsec) / 1e9;
    int timed_out = RL_ISSTATE(RL_STATE_TIMEOUT) != 0;
    fprintf(stderr, "[%.3fs %s]", elapsed, timed_out ? "timeout" : line ? "line" : "EOF");
    if (seconds ? (line || !timed_out || elapsed < seconds - 0.01)
                : (!line || timed_out || strcmp(line, "ok")))
        exit(EXIT_FAILURE);
    free(line);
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
    if (rl_bind_key(0x0f, change_timeout) || rl_bind_key(0x10, change_timeout))
        return EXIT_FAILURE;
    check_read("set> ", 0);
    check_read("after-set> ", 1);
    rl_set_timeout(2, 0);
    check_read("clear> ", 2);
    check_read("after-clear> ", 0);
    rl_startup_hook = startup;
    check_read("hook> ", 0);
    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
