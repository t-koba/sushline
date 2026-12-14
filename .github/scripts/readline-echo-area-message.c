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

static void report_bytes(const char *text) {
    for (const unsigned char *byte = (const unsigned char *)text; *byte; ++byte)
        fprintf(stderr, "%02x", (unsigned int)*byte);
    fputc('\n', stderr);
    fflush(stderr);
}

static int control_redisplay(int count, int key) {
    (void)count;
    (void)key;
    rl_forced_update_display();
    fputs("probe_control_redisplay_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int show_marker(int count, int key) {
    (void)count;
    (void)key;
    rl_message("P6_ECHO_AREA_MARKER");
    fputs("probe_show_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int show_redisplay(int count, int key) {
    (void)count;
    (void)key;
    rl_message("P6_ECHO_AREA_MARKER");
    rl_redisplay();
    fputs("probe_redisplay_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int show_forced_update(int count, int key) {
    (void)count;
    (void)key;
    rl_message("P6_ECHO_AREA_MARKER");
    rl_forced_update_display();
    fputs("probe_forced_update_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int hide_marker(int count, int key) {
    (void)count;
    (void)key;
    rl_clear_message();
    rl_forced_update_display();
    fputs("probe_clear_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

int main(int argc, char **argv) {
    int multiline = argc == 2 && strcmp(argv[1], "--multiline") == 0;
    int invalid_prompt = argc == 2 && strcmp(argv[1], "--invalid-prompt") == 0;
    if (argc > 2 || (argc == 2 && !multiline && !invalid_prompt)) {
        fputs("Usage: probe [--multiline|--invalid-prompt]\n", stderr);
        return EXIT_FAILURE;
    }

    Dl_info library;
    if (rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library)) {
        fputs("Could not identify the loaded Readline 8.3 library\n", stderr);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "library=%s\n", library.dli_fname);
    fflush(stderr);

    if (setlocale(LC_CTYPE, "") == NULL) {
        fputs("Could not activate the LC_CTYPE locale\n", stderr);
        return EXIT_FAILURE;
    }

    rl_initialize();
    if (rl_bind_key('^', control_redisplay)) {
        fputs("Could not bind the forced-redisplay control\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_key('!', show_marker)) {
        fputs("Could not bind the echo-area message probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_key('@', show_redisplay)) {
        fputs("Could not bind the echo-area redisplay probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_key('$', show_forced_update)) {
        fputs("Could not bind the forced-update message probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_key('~', hide_marker)) {
        fputs("Could not bind the echo-area clear probe\n", stderr);
        return EXIT_FAILURE;
    }

    static char invalid_prompt_bytes[] = {'P', (char)0xff, '>', ' ', '\0'};
    const char *prompt_text = multiline ? "BANNER\r\nprompt> "
        : invalid_prompt ? invalid_prompt_bytes : "prompt> ";
    char *line = readline(prompt_text);
    if (!line) return EXIT_FAILURE;
    fputs("accepted=", stderr);
    report_bytes(line);
    free(line);
    return EXIT_SUCCESS;
}
