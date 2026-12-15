/* rl_insert_text return counts in startup hooks and bound commands. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static int command_calls;

static void print_hex(const char *label, const char *line) {
    fprintf(stderr, "[%s=", label);
    if (line)
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
    fprintf(stderr, "]");
}

static int startup(void) {
    int inserted = rl_insert_text("\xffX");
    fprintf(stderr, "[startup ins=%d point=%d]", inserted, rl_point);
    rl_startup_hook = NULL;
    return 0;
}

static int insert_command(int count, int key) {
    (void)count;
    (void)key;
    if (command_calls++ == 0) {
        int inserted = rl_insert_text("\xffX");
        fprintf(stderr, "[cmd ins=%d point=%d]", inserted, rl_point);
    } else {
        int empty = rl_insert_text("");
        int inserted = rl_insert_text("YZ");
        fprintf(stderr, "[counts=%d,%d point=%d]", empty, inserted, rl_point);
    }
    return 0;
}

static int check_line(const char *label, const char *prompt, const char *expected) {
    char *line = readline(prompt);
    print_hex(label, line);
    int ok = line && strcmp(line, expected) == 0;
    free(line);
    if (!ok)
        fprintf(stderr, "[fail %s expected=%s]", label, expected);
    return ok ? 0 : EXIT_FAILURE;
}

int main(int argc, char **argv) {
    Dl_info library;
    if (argc != 2 || rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library))
        return EXIT_FAILURE;
    char *path = realpath(library.dli_fname, NULL);
    if (!path || strcmp(path, argv[1]))
        return EXIT_FAILURE;
    free(path);
    rl_initialize();
    if (rl_bind_key(0x0e, insert_command))
        return EXIT_FAILURE;
    rl_startup_hook = startup;
    if (check_line("line1", "one> ", "\xffXab"))
        return EXIT_FAILURE;
    if (check_line("line2", "two> ", "a\xffXb"))
        return EXIT_FAILURE;
    if (check_line("line3", "three> ", "ab"))
        return EXIT_FAILURE;
    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
