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

int main(void) {
    Dl_info library;
    if (!dladdr((void *)rl_filename_completion_function, &library)) {
        fputs("Could not locate the loaded Readline library\n", stderr);
        return EXIT_FAILURE;
    }
    printf("readline_release=%d.%d\n", rl_readline_version >> 8, rl_readline_version & 0xff);
    printf("readline_library=%s\n", library.dli_fname);
    fflush(stdout);
    if (rl_readline_version != RL_READLINE_VERSION) return EXIT_FAILURE;
    if (setlocale(LC_CTYPE, "") == NULL || MB_CUR_MAX < 2) {
        fputs("The probe requires a multibyte LC_CTYPE locale\n", stderr);
        return EXIT_FAILURE;
    }
    printf("readline_multibyte_max=%zu\n", (size_t)MB_CUR_MAX);
    fflush(stdout);

    rl_initialize();
    rl_num_chars_to_read = 2;

    char *line = readline("probe> ");
    if (!line) return EXIT_FAILURE;
    size_t length = strlen(line);
    printf("accepted_length=%zu\n", length);
    fputs("accepted_hex=", stdout);
    for (size_t i = 0; i < length; ++i)
        printf("%02x", (unsigned int)(unsigned char)line[i]);
    fputc('\n', stdout);
    free(line);
    return EXIT_SUCCESS;
}
