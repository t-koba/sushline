#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static const char *const matches[] = {"alfa", "alpine", "alps", NULL};
static const char *const menu_matches[] = {"alfa", "alpine", "alps", NULL};
static const char *source;
static int filename_desired;
static int ignore_calls;
static int entry_calls;
static int direct_calls;
static int menu_calls;

static char *copy_candidate(const char *candidate) {
    char *copy = strdup(candidate);
    if (!copy) exit(EXIT_FAILURE);
    return copy;
}

static char *entry(const char *text, int state) {
    (void)text;
    ++entry_calls;
    rl_filename_completion_desired = filename_desired;
    const char *candidate = state >= 0 && state < 3 ? matches[state] : NULL;
    fprintf(stderr, "entry source=%s state=%d filename_desired=%d candidate=%s\n",
            source, state, rl_filename_completion_desired,
            candidate ? candidate : "(null)");
    return candidate ? copy_candidate(candidate) : NULL;
}

static char *direct_entry(const char *text, int state) {
    (void)text;
    ++direct_calls;
    rl_filename_completion_desired = filename_desired;
    const char *candidate = state >= 0 && state < 3 ? matches[state] : NULL;
    fprintf(stderr, "direct_generator state=%d filename_desired=%d candidate=%s\n",
            state, rl_filename_completion_desired,
            candidate ? candidate : "(null)");
    return candidate ? copy_candidate(candidate) : NULL;
}

static char **attempted_completion(const char *text, int start, int end) {
    (void)start;
    (void)end;
    fprintf(stderr, "attempted_completion source=direct type=%d key=%d\n",
            rl_completion_type, rl_completion_invoking_key);
    rl_attempted_completion_over = 1;
    return rl_completion_matches(text, direct_entry);
}

static char *menu_entry(const char *text, int state) {
    ++menu_calls;
    rl_filename_completion_desired = filename_desired;
    const char *candidate = state >= 0 && state < 3 ? menu_matches[state] : NULL;
    fprintf(stderr, "menu_generator state=%d filename_desired=%d candidate=%s\n",
            state, rl_filename_completion_desired,
            candidate ? candidate : "(null)");
    (void)text;
    return candidate ? copy_candidate(candidate) : NULL;
}

static int ignore_completions(char **items) {
    ++ignore_calls;
    fprintf(stderr,
            "ignore_call=%d source=%s type=%d key=%d filename_desired=%d\n",
            ignore_calls, source, rl_completion_type, rl_completion_invoking_key,
            rl_filename_completion_desired);
    for (int i = 0; items && items[i] && i < 16; ++i)
        fprintf(stderr, "ignore_match[%d]=%s\n", i, items[i]);
    return 0;
}

static rl_command_func_t *operation(const char *name) {
    if (strcmp(name, "normal") == 0) return rl_complete;
    if (strcmp(name, "possible") == 0) return rl_possible_completions;
    if (strcmp(name, "insert-all") == 0) return rl_insert_completions;
    if (strcmp(name, "menu") == 0) return rl_menu_complete;
    return NULL;
}

int main(int argc, char **argv) {
    Dl_info library;
    if (!dladdr((void *)rl_filename_completion_function, &library)) {
        fputs("Could not locate the loaded Readline library\n", stderr);
        return EXIT_FAILURE;
    }
    printf("readline_release=%d.%d\n", rl_readline_version >> 8,
           rl_readline_version & 0xff);
    printf("readline_library=%s\n", library.dli_fname);
    fflush(stdout);
    if (rl_readline_version != RL_READLINE_VERSION || argc != 3)
        return EXIT_FAILURE;

    source = argv[1];
    rl_initialize();
    rl_ignore_some_completions_function = ignore_completions;
    rl_completion_entry_function = entry;
    if (strcmp(source, "entry-file") == 0 || strcmp(source, "menu-file") == 0 ||
        strcmp(source, "direct-file") == 0)
        filename_desired = 1;
    if (strcmp(source, "direct") == 0 || strcmp(source, "direct-file") == 0)
        rl_attempted_completion_function = attempted_completion;
    if (strcmp(source, "menu") == 0 || strcmp(source, "menu-file") == 0 ||
        strcmp(source, "registered-menu") == 0)
        rl_menu_completion_entry_function = menu_entry;

    rl_command_func_t *command = operation(argv[2]);
    if (!command) return EXIT_FAILURE;
    rl_bind_key('\t', command);

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    printf("TRACE_COUNTS source=%s ignore=%d entry=%d direct=%d menu=%d\n",
           source, ignore_calls, entry_calls, direct_calls, menu_calls);
    free(line);
    return EXIT_SUCCESS;
}
