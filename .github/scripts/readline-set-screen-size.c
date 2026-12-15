/* In-read rl_set_screen_size resize: before/after size and redisplay. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static void print_hex(const char *label, const char *line) {
    fprintf(stderr, "[%s=", label);
    if (line)
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
    fprintf(stderr, "]");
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

static int command_resize_only(int count, int key) {
    (void)count;
    (void)key;
    int before_rows = -1, before_cols = -1, after_rows = -1, after_cols = -1;
    rl_get_screen_size(&before_rows, &before_cols);
    rl_set_screen_size(9, 17);
    rl_get_screen_size(&after_rows, &after_cols);
    fprintf(stderr, "[resize-only before=%dx%d after=%dx%d]", before_rows, before_cols,
            after_rows, after_cols);
    /* No forced redisplay: without it the resize alone must not repaint, and
     * the plain post-command redisplay emits nothing either. */
    return 0;
}

static int command_resize(int count, int key) {
    (void)count;
    (void)key;
    int before_rows = -1, before_cols = -1, after_rows = -1, after_cols = -1;
    rl_get_screen_size(&before_rows, &before_cols);
    rl_set_screen_size(9, 17);
    rl_get_screen_size(&after_rows, &after_cols);
    fprintf(stderr, "[resize before=%dx%d after=%dx%d]", before_rows, before_cols,
            after_rows, after_cols);
    /* Elicit an observable repaint at the new size: without it the redisplay
     * is a no-op and the terminal shows no effect from the resize. */
    rl_forced_update_display();
    return 0;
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
    if (rl_bind_key(0x06, command_resize_only))
        return EXIT_FAILURE;
    if (rl_bind_key(0x07, command_resize))
        return EXIT_FAILURE;

    if (check_line("line1", "s> ", "abcd"))
        return EXIT_FAILURE;

    /* Restore the known size outside the read so the forced-update stage
     * starts from 24x80 again. */
    int restored_rows = -1, restored_cols = -1;
    rl_set_screen_size(24, 80);
    rl_get_screen_size(&restored_rows, &restored_cols);
    fprintf(stderr, "[restored=%dx%d]", restored_rows, restored_cols);

    if (check_line("line2", "s> ", "abcd"))
        return EXIT_FAILURE;

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
