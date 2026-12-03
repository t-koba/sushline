#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static char *rewrite(char *word, int length) {
    fprintf(stderr, "rewrite_word=%s length=%d\n", word, length);
    if (strcmp(word, "typed-name") != 0) return word;
    char *prefix = strdup("rea");
    if (!prefix) exit(EXIT_FAILURE);
    return prefix;
}

static char *rewrite_entry(char *name, int length) {
    fprintf(stderr, "rewrite_entry=%s length=%d\n", name, length);
    const char *alias;
    if (strcmp(name, ".raw-\xff") == 0) alias = "real-one";
    else if (strcmp(name, ".") == 0) alias = "real-two";
    else return name;
    char *entry = strdup(alias);
    if (!entry) exit(EXIT_FAILURE);
    return entry;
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

    rl_completion_rewrite_hook = rewrite;
    if (argc == 2 && strcmp(argv[1], "--entry") == 0)
        rl_filename_rewrite_hook = rewrite_entry;
    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    printf("READLINE_ACCEPTED:%s\n", line);
    free(line);
    return EXIT_SUCCESS;
}
