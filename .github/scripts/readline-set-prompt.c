#define _GNU_SOURCE
#include <dlfcn.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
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

static void report_point(const char *name) {
    fprintf(stderr, "%s=%d\n", name, rl_point);
    fflush(stderr);
}

static int replace_prompt(int count, int key) {
    (void)count;
    (void)key;
    report_hex("line_before_prompt_hex", rl_line_buffer);
    report_point("point_before_prompt");
    rl_set_prompt("new> ");
    rl_on_new_line();
    rl_redisplay();
    report_hex("line_after_prompt_hex", rl_line_buffer);
    report_point("point_after_prompt");
    fputs("prompt_callback_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int replace_shared_prefix_prompt(int count, int key) {
    (void)count;
    (void)key;
    report_hex("line_before_prompt_hex", rl_line_buffer);
    report_point("point_before_prompt");
    rl_set_prompt("\001\033[32m\002");
    rl_on_new_line();
    rl_redisplay();
    report_hex("line_after_prompt_hex", rl_line_buffer);
    report_point("point_after_prompt");
    fputs("prompt_callback_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

int main(int argc, char **argv) {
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
    int shared = (argc > 1 && strcmp(argv[1], "shared-prefix") == 0);
    int shared_middle = (argc > 1 && strcmp(argv[1], "shared-prefix-middle") == 0);
    int shared_prompt = shared || shared_middle;
    rl_initialize();
    if (shared_prompt) {
        if (rl_bind_key(0x0f, replace_shared_prefix_prompt) != 0) {
            fputs("Could not bind the prompt replacement command\n", stderr);
            return EXIT_FAILURE;
        }
    } else {
        if (argc > 1) {
            fputs("Unknown probe mode\n", stderr);
            return EXIT_FAILURE;
        }
        if (rl_bind_key(0x0f, replace_prompt) != 0) {
            fputs("Could not bind the prompt replacement command\n", stderr);
            return EXIT_FAILURE;
        }
    }

    char *line = readline(shared_prompt ? "\001\033[31m\002" : "old> ");
    if (!line) {
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("accepted_hex", line);
    free(line);
    return EXIT_SUCCESS;
}
