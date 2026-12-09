#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static int fullquote = 1;
static int quote_calls;

static char *generate_match(const char *text, int state) {
    (void)text;
    if (state != 0) return NULL;
    rl_filename_completion_desired = 0;
    rl_filename_quoting_desired = 1;
    rl_full_quoting_desired = fullquote;
    rl_filename_quote_characters = "#";
    rl_completion_suppress_append = 1;
    char *copy = strdup("a#b");
    if (!copy) exit(EXIT_FAILURE);
    return copy;
}

static char **attempted_completion(const char *text, int start, int end) {
    (void)start;
    (void)end;
    return rl_completion_matches(text, generate_match);
}

static char *quote_filename(char *text, int match_type, char *quote_pointer) {
    (void)match_type;
    if (quote_pointer) *quote_pointer = '\0';
    ++quote_calls;
    size_t length = strlen(text);
    char *quoted = malloc(length * 2 + 1);
    if (!quoted) exit(EXIT_FAILURE);
    size_t index = 0;
    for (size_t source = 0; source < length; ++source) {
        if (text[source] == '#') quoted[index++] = '\\';
        quoted[index++] = text[source];
    }
    quoted[index] = '\0';
    return quoted;
}

static void print_hex(const char *name, const char *value) {
    printf("%s=", name);
    for (const unsigned char *byte = (const unsigned char *)value; *byte; ++byte) {
        printf("%02x", *byte);
    }
    putchar('\n');
}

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

    rl_initialize();
    rl_attempted_completion_function = attempted_completion;
    rl_filename_quoting_function = quote_filename;
    rl_completer_quote_characters = "'\"";

    fputs("first_prompt\n", stderr);
    fflush(stderr);
    char *first = readline("probe> ");
    if (!first) return EXIT_FAILURE;
    print_hex("first_accepted_hex", first);
    printf("first_quote_calls=%d\n", quote_calls);
    free(first);

    fullquote = 0;
    fputs("second_prompt\n", stderr);
    fflush(stderr);
    char *second = readline("probe> ");
    if (!second) return EXIT_FAILURE;
    print_hex("second_accepted_hex", second);
    printf("second_quote_calls=%d\n", quote_calls);
    free(second);
    return EXIT_SUCCESS;
}
