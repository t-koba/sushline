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

static const char *const duplicate_candidates[] = {
    "./match-\xc3\xa9", "./match-\xc3x", "./match-\xc3\xaa", "./match-\xc3\xa9", NULL,
};

static const char *const single_candidates[] = {
    "./match-file", "./match-file", NULL,
};

static const char *const equal_scalar_candidates[] = {
    "./match-\xc3\xa9x", "./match-\xc3\xa9y", "./match-\xc3x", "./match-\xc3\xff", NULL,
};

static const char *const *generated_candidates;

static char *generate_match(const char *text, int state) {
    (void)text;
    return generated_candidates[state] ? strdup(generated_candidates[state]) : NULL;
}

static char **attempted_completion(const char *text, int start, int end) {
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

    const char *fixture = getenv("READLINE_PROBE_GENERATED_MATCHES");
    if (fixture) {
        if (strcmp(fixture, "duplicate") == 0) generated_candidates = duplicate_candidates;
        else if (strcmp(fixture, "single") == 0) generated_candidates = single_candidates;
        else if (strcmp(fixture, "equal-scalar") == 0) generated_candidates = equal_scalar_candidates;
        else return EXIT_FAILURE;
        rl_attempted_completion_function = attempted_completion;
    }

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
