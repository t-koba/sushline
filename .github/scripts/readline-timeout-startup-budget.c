/* Startup hook exceeding the timeout budget: ready vs stuffed input outcomes. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <time.h>
#include <unistd.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static struct timespec setup_ts;
static int mode;
static int timeout_fires;

static long long elapsed_ms(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (long long)(now.tv_sec - setup_ts.tv_sec) * 1000 +
           (now.tv_nsec - setup_ts.tv_nsec) / 1000000;
}

static const char *buf(void) {
    return rl_line_buffer ? rl_line_buffer : "(null)";
}

static int on_timeout(void) {
    timeout_fires++;
    fprintf(stderr, "[timeout-fired n=%d ms=%lld]", timeout_fires, elapsed_ms());
    return 0;
}

static int on_pre_input(void) {
    fprintf(stderr, "[preinput-%d ms=%lld line=%s]", mode, elapsed_ms(), buf());
    rl_pre_input_hook = NULL;
    return 0;
}

static int startup_sleep(void) {
    usleep(90000);
    if (mode == 0) {
        /* The driver enqueues x LF before spawning, so terminal input must
           already be ready when this hook returns. */
        fd_set ready;
        FD_ZERO(&ready);
        FD_SET(fileno(rl_instream), &ready);
        struct timeval none = {0, 0};
        int is_ready = select(fileno(rl_instream) + 1, &ready, NULL, NULL, &none) > 0 &&
                       FD_ISSET(fileno(rl_instream), &ready);
        fprintf(stderr, "[startup-ready=%d]", is_ready);
    }
    if (mode == 1) {
        rl_stuff_char('x');
        rl_stuff_char('\n');
    }
    rl_startup_hook = NULL;
    return 0;
}

/* Returns the accepted line (caller frees) or NULL on timeout. */
static char *run_read(const char *label, const char *prompt) {
    rl_set_timeout(0, 50000);
    clock_gettime(CLOCK_MONOTONIC, &setup_ts);
    char *line = readline(prompt);
    fprintf(stderr, "[%s=%s]", label, line ? line : "null");
    return line;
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

    /* A: ready terminal input arrives while the 90 ms startup runs. */
    mode = 0;
    rl_startup_hook = startup_sleep;
    rl_pre_input_hook = on_pre_input;
    char *line = run_read("result-a", "a> ");
    int ok_a = line == NULL;
    free(line);

    /* A2: whatever the timed-out read left in the terminal queue. */
    mode = 0;
    rl_pre_input_hook = on_pre_input;
    rl_clear_timeout();
    clock_gettime(CLOCK_MONOTONIC, &setup_ts);
    line = readline("a2> ");
    fprintf(stderr, "[a2=%s]", line ? line : "null");
    int ok_a2 = line && (strcmp(line, "x") == 0 || strcmp(line, "") == 0);
    free(line);

    /* B: x LF stuffed inside the startup hook. */
    mode = 1;
    rl_startup_hook = startup_sleep;
    rl_pre_input_hook = on_pre_input;
    line = run_read("result-b", "b> ");
    int ok_b = line && strcmp(line, "x") == 0;
    free(line);

    /* C: x LF stuffed before the read, startup hook still sleeps. */
    rl_stuff_char('x');
    rl_stuff_char('\n');
    mode = 2;
    rl_startup_hook = startup_sleep;
    rl_pre_input_hook = on_pre_input;
    line = run_read("result-c", "c> ");
    int ok_c = line && strcmp(line, "x") == 0;
    free(line);

    fputs("[done]", stderr);
    if (!ok_a || !ok_a2 || !ok_b || !ok_c)
        return EXIT_FAILURE;
    return EXIT_SUCCESS;
}
