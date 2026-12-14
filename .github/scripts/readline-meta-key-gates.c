#define _GNU_SOURCE
#include <dlfcn.h>
#include <langinfo.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

int main(void) {
    Dl_info library;
    if (rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library)) {
        fputs("Could not identify the loaded Readline 8.3 library\n", stderr);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "library=%s\n", library.dli_fname);
    fprintf(
        stderr,
        "readline_release=%d.%d\n",
        rl_readline_version >> 8,
        rl_readline_version & 0xff
    );
    fflush(stderr);

    /* A C process starts in the C locale regardless of LC_ALL; activate the
       environment locale so the measured case is the requested one. */
    if (!setlocale(LC_ALL, "")) {
        fputs("setlocale failed\n", stderr);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "locale=%s\n", setlocale(LC_ALL, NULL));
    fprintf(stderr, "codeset=%s\n", nl_langinfo(CODESET));
    fflush(stderr);

    char *line = readline("META> ");
    if (!line) {
        fputs("accepted_eof\n", stderr);
        return EXIT_FAILURE;
    }
    fputs("accepted_hex=", stderr);
    for (const unsigned char *byte = (const unsigned char *)line; *byte; ++byte)
        fprintf(stderr, "%02x", (unsigned int)*byte);
    fputc('\n', stderr);
    fprintf(stderr, "accepted_length=%zu\n", strlen(line));
    fflush(stderr);
    free(line);
    return EXIT_SUCCESS;
}
