#include <readline/history.h>
#include <readline/readline.h>

#include <stdio.h>
#include <stdlib.h>

int main(void) {
    clear_history();
    add_history("echo alpha");
    history_quoting_state = '"';
    history_quotes_inhibit_expansion = 0;

    char input[] = "^alpha^beta^";
    char *output = NULL;
    int status = history_expand(input, &output);

    printf("readline_release=%d.%d status=%d output_hex=", rl_readline_version >> 8,
           rl_readline_version & 0xff, status);
    if (output != NULL) {
        for (const unsigned char *byte = (const unsigned char *)output; *byte; ++byte) {
            printf("%02x", *byte);
        }
    } else {
        printf("(null)");
    }
    putchar('\n');
    free(output);
    clear_history();
    return 0;
}
