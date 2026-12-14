#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static const char *const ambiguous_matches[] = {"alpha", "alpine", "alps", NULL};
static const char *const unique_match[] = {"only", NULL};
static const char *const *candidates = ambiguous_matches;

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
    fprintf(stderr, "attempt type=%d key=%d\n", rl_completion_type, rl_completion_invoking_key);
    rl_attempted_completion_over = 1;
    return rl_completion_matches(text, generate_match);
}

static char *menu_completion_entry(const char *entry, int what) {
    fprintf(stderr, "menu_entry entry=%s what=%d\n", entry ? entry : "(null)", what);
    if (!entry) return NULL;
    const char *prefix = "hook-";
    size_t length = strlen(prefix) + strlen(entry) + 1;
    char *copy = malloc(length);
    if (!copy) exit(EXIT_FAILURE);
    snprintf(copy, length, "%s%s", prefix, entry);
    return copy;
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
    if (argc != 2) return EXIT_FAILURE;

    rl_initialize();
    rl_attempted_completion_function = attempted_completion;
    rl_menu_completion_entry_function = menu_completion_entry;
    if (strcmp(argv[1], "menu") == 0) {
        rl_bind_key('\t', rl_menu_complete);
    } else if (strcmp(argv[1], "menu-backward") == 0) {
        rl_bind_key('\t', rl_menu_complete);
        rl_bind_keyseq("\033[Z", rl_menu_complete_backward);
    } else if (strcmp(argv[1], "possible") == 0) {
        rl_bind_key('\t', rl_possible_completions);
    } else if (strcmp(argv[1], "menu-unique") == 0) {
        candidates = unique_match;
        rl_bind_key('\t', rl_menu_complete);
    } else {
        return EXIT_FAILURE;
    }

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
