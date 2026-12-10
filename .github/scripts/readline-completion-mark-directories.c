#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static int override_mark = 1;
static int callback_calls;

static char *generate_match(const char *text, int state) {
    const char *spelling = "./real-dir";
    if (text != NULL && strstr(text, "link") != NULL) {
        spelling = "./link-dir";
    }
    if (state != 0) return NULL;
    char *candidate = strdup(spelling);
    if (!candidate) exit(EXIT_FAILURE);
    return candidate;
}

static char **attempted_completion(const char *text, int start, int end) {
    (void)start;
    (void)end;
    ++callback_calls;
    (void)rl_variable_bind("mark-directories", override_mark ? "on" : "off");
    rl_filename_completion_desired = 1;
    rl_attempted_completion_over = 1;
    return rl_completion_matches(text, generate_match);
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
    printf("mark_directories_symbol=%s\n",
           dlsym(RTLD_DEFAULT, "rl_completion_mark_directories") ? "available" : "unavailable");

    if (argc == 2 && strcmp(argv[1], "--override-on") == 0) {
        override_mark = 1;
    } else if (argc == 2 && strcmp(argv[1], "--override-off") == 0) {
        override_mark = 0;
    } else {
        fputs("Usage: probe --override-on|--override-off\n", stderr);
        return EXIT_FAILURE;
    }

    rl_attempted_completion_function = attempted_completion;

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    fprintf(stderr, "mark_directories_callback_calls=%d\n", callback_calls);
    free(line);
    return EXIT_SUCCESS;
}
