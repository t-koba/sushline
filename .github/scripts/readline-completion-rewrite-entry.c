#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static char *rewrite_entry(char *name, int length) {
    (void)length;
    fprintf(stderr, "rewrite_entry=%s length=%d\n", name, length);
    if (strcmp(name, "real-dir") == 0) {
        char *alias = strdup("alias-dir");
        if (!alias) exit(EXIT_FAILURE);
        return alias;
    }
    return name;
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

    rl_filename_rewrite_hook = rewrite_entry;
    /* No stat hook: the point is the default classification of the alias.
       The bounded possible-completions run reuses the same hook; the single
       alias-dir row keeps the listing to one line. */

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
