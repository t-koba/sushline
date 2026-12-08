/* Bounded probe for changing rl_num_chars_to_read from a bound command
 * while blocking readline is active on pinned GNU Readline 8.3.
 *
 * The read starts with rl_num_chars_to_read=2. The bound Ctrl-O (0x0f)
 * command records the cutoff before and after it assigns 4, along with the
 * line-buffer bytes at each point. The driver then supplies "bcd" with no
 * newline: the pinned 8.3-p6 oracle accepts "abcd" through the revised
 * cutoff, which distinguishes the change from the initial limit of 2.
 */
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

static int callback_count = 0;

static int change_cutoff(int count, int key) {
    (void)count;
    (void)key;
    ++callback_count;
    fprintf(stderr, "cutoff_before=%d\n", rl_num_chars_to_read);
    fflush(stderr);
    report_hex("line_before_hex", rl_line_buffer);
    rl_num_chars_to_read = 4;
    fprintf(stderr, "cutoff_after=%d\n", rl_num_chars_to_read);
    fflush(stderr);
    report_hex("line_after_hex", rl_line_buffer);
    fprintf(stderr, "cutoff_callback_called=%d\n", callback_count);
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
    /* Cutoff under test: the requested limit starts at 2 and the bound
     * command revises it to 4 while the blocking read is active. */
    rl_num_chars_to_read = 2;
    fprintf(stderr, "cutoff_initial=%d\n", rl_num_chars_to_read);
    fflush(stderr);
    if (rl_bind_key(0x0f, change_cutoff) != 0) {
        fputs("Could not bind the cutoff-change command\n", stderr);
        return EXIT_FAILURE;
    }

    char *line = readline("cutoff> ");
    if (!line) {
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("accepted_hex", line);
    fprintf(stderr, "cutoff_final=%d\n", rl_num_chars_to_read);
    fflush(stderr);
    free(line);
    return EXIT_SUCCESS;
}
