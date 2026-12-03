#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static char *generate_match(const char *text, int state) {
    (void)text;
    if (state != 0) return NULL;
    char *candidate = strdup("./alias-dir");
    if (!candidate) exit(EXIT_FAILURE);
    return candidate;
}

static char **attempted_completion(const char *text, int start, int end) {
    (void)start;
    (void)end;
    rl_filename_completion_desired = 1;
    rl_attempted_completion_over = 1;
    return rl_completion_matches(text, generate_match);
}

static int rewrite_stat_path(char **path) {
    if (strcmp(*path, "./alias-dir") != 0) return 0;
    char *target = strdup("./real-dir");
    if (!target) exit(EXIT_FAILURE);
    free(*path);
    *path = target;
    return 1;
}

int main(int argc, char **argv) {
    Dl_info library;
    if (!dladdr((void *)rl_filename_completion_function, &library)) {
        fputs("Could not locate the loaded Readline library\n", stderr);
        return EXIT_FAILURE;
    }
    printf("readline_release=%d.%d\n", rl_readline_version >> 8, rl_readline_version & 0xff);
    printf("readline_library=%s\n", library.dli_fname);
    if (rl_readline_version != RL_READLINE_VERSION) return EXIT_FAILURE;

    rl_attempted_completion_function = attempted_completion;
    if (argc == 2 && strcmp(argv[1], "--map-alias") == 0)
        rl_filename_stat_hook = rewrite_stat_path;
    else if (argc != 1)
        return EXIT_FAILURE;

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
