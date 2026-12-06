#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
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

static void custom_redisplay(void) {
    fputs("[CUSTOM_REDISPLAY]", stdout);
    fflush(stdout);
    fprintf(stderr, "redisplay=%d:", rl_point);
    report_bytes(rl_line_buffer);
}

int main(void) {
    Dl_info library;
    if (rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library)) {
        fputs("Could not identify the loaded Readline 8.3 library\n", stderr);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "library=%s\n", library.dli_fname);
    fflush(stderr);

    rl_redisplay_function = custom_redisplay;
    char *line = readline("REDISPLAY_DEFAULT_PROMPT> ");
    if (!line) return EXIT_FAILURE;
    fputs("accepted=", stderr);
    report_bytes(line);
    free(line);
    return EXIT_SUCCESS;
}
