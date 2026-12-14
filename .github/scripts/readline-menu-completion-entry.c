#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static const char *const completion_matches[] = {"alpha", "alpine", "alps", NULL};
static const char *const menu_matches[] = {"alfa", "alpine", "alps", NULL};
static const char *const unique_match[] = {"only", NULL};
static const char *const space_match[] = {"al fa", NULL};
static const char *const dir_match[] = {"aldir", NULL};
static const char *const *candidates = completion_matches;
static const char *const *menu_candidates = menu_matches;
static int menu_filename_desired = 0;

static char *generate_match(const char *text, int state) {
    (void)text;
    const char *match = candidates[state];
    if (!match) return NULL;
    char *copy = strdup(match);
    if (!copy) exit(EXIT_FAILURE);
    return copy;
}

static char *menu_completion_entry(const char *text, int state) {
    const char *entry = state >= 0 ? menu_candidates[state] : NULL;
    if (menu_filename_desired)
        rl_filename_completion_desired = 1;
    fprintf(stderr, "menu_entry text=%s state=%d filename_desired=%d candidate=%s\n",
            text ? text : "(null)", state, rl_filename_completion_desired,
            entry ? entry : "(null)");
    if (!entry) return NULL;
    char *copy = strdup(entry);
    if (!copy) exit(EXIT_FAILURE);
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
    rl_completion_entry_function = generate_match;
    rl_menu_completion_entry_function = menu_completion_entry;
    if (strcmp(argv[1], "menu") == 0 || strcmp(argv[1], "menu-first") == 0) {
        rl_bind_key('\t', rl_menu_complete);
    } else if (strcmp(argv[1], "menu-backward") == 0) {
        rl_bind_key('\t', rl_menu_complete);
        rl_bind_keyseq("\033[Z", rl_backward_menu_complete);
    } else if (strcmp(argv[1], "possible") == 0) {
        rl_bind_key('\t', rl_possible_completions);
    } else if (strcmp(argv[1], "menu-unique") == 0) {
        candidates = unique_match;
        menu_candidates = unique_match;
        rl_bind_key('\t', rl_menu_complete);
    } else if (strcmp(argv[1], "menu-space") == 0) {
        menu_candidates = space_match;
        menu_filename_desired = 0;
        rl_bind_key('\t', rl_menu_complete);
    } else if (strcmp(argv[1], "menu-filename") == 0) {
        menu_candidates = space_match;
        menu_filename_desired = 1;
        rl_bind_key('\t', rl_menu_complete);
    } else if (strcmp(argv[1], "menu-filename-dir") == 0) {
        menu_candidates = dir_match;
        menu_filename_desired = 1;
        rl_bind_key('\t', rl_menu_complete);
    } else if (strcmp(argv[1], "menu-plain-dir") == 0) {
        menu_candidates = dir_match;
        menu_filename_desired = 0;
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
