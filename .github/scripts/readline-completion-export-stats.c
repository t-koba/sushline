#define _GNU_SOURCE
#include <dlfcn.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static char *duplicate_match(const char *text, int state) {
    static const char *const candidates[] = {
        "./match-\xc3\xa9", "./match-\xc3x", "./match-\xc3\xaa", "./match-\xc3\xa9",
    };
    (void)text;
    return (size_t)state < sizeof candidates / sizeof *candidates ? strdup(candidates[state]) : NULL;
}

static char *repeat_single_match(const char *text, int state) {
    (void)text;
    return state == 0 || state == 1 ? strdup("./match-file") : NULL;
}

static rl_compentry_func_t *generate_match;

static char **duplicate_matches(const char *text, int start, int end) {
    (void)start;
    (void)end;
    rl_filename_completion_desired = 1;
    rl_attempted_completion_over = 1;
    return rl_completion_matches(text, generate_match);
}

int main(void) {
    Dl_info library;
    if (!dladdr((void *)rl_filename_completion_function, &library)) {
        fputs("Could not locate the loaded Readline library\n", stderr);
        return EXIT_FAILURE;
    }
    printf("readline_release=%d.%d\n", rl_readline_version >> 8, rl_readline_version & 0xff);
    printf("readline_library=%s\n", library.dli_fname);
    if (rl_readline_version != RL_READLINE_VERSION) return EXIT_FAILURE;
    if (!setlocale(LC_ALL, "")) return EXIT_FAILURE;

    const char *fixture = getenv("READLINE_PROBE_DUPLICATE_MATCHES");
    if (fixture) {
        generate_match = strcmp(fixture, "single") == 0 ? repeat_single_match : duplicate_match;
        rl_attempted_completion_function = duplicate_matches;
    }

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
