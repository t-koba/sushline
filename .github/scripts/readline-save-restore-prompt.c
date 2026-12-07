#define _GNU_SOURCE
#include <dlfcn.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static void report_hex(const char *name, const char *text) {
    fprintf(stderr, "%s=", name);
    if (text) {
        for (const unsigned char *byte = (const unsigned char *)text; *byte; ++byte)
            fprintf(stderr, "%02x", (unsigned int)*byte);
    }
    fputc('\n', stderr);
    fflush(stderr);
}

static int save_and_replace_prompt(int count, int key) {
    (void)count;
    (void)key;
    report_hex("line_before_save_hex", rl_line_buffer);
    rl_save_prompt();
    fputs("save_called=1\n", stderr);
    fflush(stderr);
    rl_set_prompt("new> ");
    rl_on_new_line();
    rl_redisplay();
    report_hex("line_after_save_hex", rl_line_buffer);
    fputs("save_replace_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int restore_saved_prompt(int count, int key) {
    (void)count;
    (void)key;
    report_hex("line_before_restore_hex", rl_line_buffer);
    rl_restore_prompt();
    fputs("restore_called=1\n", stderr);
    fflush(stderr);
    rl_on_new_line();
    rl_redisplay();
    report_hex("line_after_restore_hex", rl_line_buffer);
    fputs("restore_callback_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

int main(void) {
    Dl_info library;
    if (rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library)) {
        fputs("Could not identify the loaded Readline 8.3 library\n", stderr);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "library=%s\n", library.dli_fname);
    fprintf(stderr, "header_version=0x%04x\n", RL_READLINE_VERSION);
    fprintf(stderr, "runtime_version=0x%04x\n", rl_readline_version);
    fflush(stderr);

    if (setlocale(LC_CTYPE, "") == NULL) {
        fputs("Could not activate the LC_CTYPE locale\n", stderr);
        return EXIT_FAILURE;
    }
    rl_initialize();
    if (rl_bind_key(0x0f, save_and_replace_prompt) != 0) {
        fputs("Could not bind the prompt save command\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_key(0x0e, restore_saved_prompt) != 0) {
        fputs("Could not bind the prompt restore command\n", stderr);
        return EXIT_FAILURE;
    }

    char *line = readline("old> ");
    if (!line) {
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("accepted_hex", line);
    free(line);
    return EXIT_SUCCESS;
}
