#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static const char *const generated_matches[] = {
    "ccc",
    "aaa",
    "bbb",
    "aaa",
    NULL,
};

static int miss_first;
static const char *const unique_match[] = {"xyz", NULL};
static const char *const ambiguous_matches[] = {"xyz", "xyw", NULL};
static const char *const *candidates = generated_matches;

static char *generate_match(const char *text, int state) {
    (void)text;
    const char *match = candidates[state];
    if (!match) return NULL;
    char *copy = strdup(match);
    if (!copy) exit(EXIT_FAILURE);
    return copy;
}

static char **attempted_completion(const char *text, int start, int end) {
    (void)start;
    (void)end;
    if (candidates != generated_matches) {
        fprintf(stderr, "attempt type=%d key=%d\n", rl_completion_type, rl_completion_invoking_key);
        rl_attempted_completion_over = 1;
        if (miss_first) {
            miss_first = 0;
            return NULL;
        }
    }
    return rl_completion_matches(text, generate_match);
}

static void display_matches(char **matches, int num_matches, int max_length) {
    fprintf(stderr, "display_matches num=%d maxlen=%d\n", num_matches, max_length);
    if (!matches) {
        fprintf(stderr, "display_matches null\n");
        return;
    }
    for (int i = 0; matches[i] != NULL && i <= 16; ++i) {
        fprintf(stderr, "display_match %d=%s\n", i, matches[i]);
    }
}

int main(int argc, char **argv) {
    Dl_info library;
    if (!dladdr((void *)rl_filename_completion_function, &library)) {
        fputs("Could not locate the loaded Readline library\n", stderr);
        return EXIT_FAILURE;
    }
    printf("readline_release=%d.%d\n", rl_readline_version >> 8, rl_readline_version & 0xff);
    printf("readline_library=%s\n", library.dli_fname);
    fflush(stdout);
    if (rl_readline_version != RL_READLINE_VERSION) return EXIT_FAILURE;

    rl_initialize();
    rl_attempted_completion_function = attempted_completion;
    if (argc == 1) {
        rl_completion_display_matches_hook = display_matches;
        rl_bind_key('\t', rl_possible_completions);
    } else {
        candidates = strcmp(argv[1], "ambiguous") == 0 ? ambiguous_matches : unique_match;
        miss_first = candidates == ambiguous_matches || strcmp(argv[1], "retry") == 0;
        if (!miss_first && strcmp(argv[1], "unique") != 0) return EXIT_FAILURE;
    }

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
