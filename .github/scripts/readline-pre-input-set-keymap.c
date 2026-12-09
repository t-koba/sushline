/* Active-map selection and lifetime probe for pinned GNU Readline 8.3.
 *
 * The probe builds two independent keymaps with distinct `a` (0x61)
 * bindings, starts the read in the first map, and installs
 * rl_pre_input_hook before the first readline() call. On its first call
 * the hook selects the second map with rl_set_keymap; later calls leave
 * the current map alone. The first `a` keystroke therefore dispatches the
 * second map's command, which inserts "BB"; the first map's command would
 * insert "AA". A second readline() call then checks the selected map's
 * lifetime: GNU Readline keeps it current in emacs mode, so the second
 * `a` also dispatches the second map. Both maps rebind CR/LF to
 * rl_newline so acceptance does not depend on inherited bindings.
 *
 * The C probe reports library identity and versions, every hook call, the
 * set-keymap selection, the dispatching commands, and both accepted lines.
 * The Python driver requires the second map's dispatch and acceptance on
 * both reads.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <readline/readline.h>
#include <readline/keymaps.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static Keymap first_map = NULL;
static Keymap second_map = NULL;
static unsigned pre_input_calls = 0;

static void report_hex(const char *name, const char *text) {
    fprintf(stderr, "%s=", name);
    if (text) {
        for (const unsigned char *byte = (const unsigned char *)text; *byte; ++byte)
            fprintf(stderr, "%02x", (unsigned int)*byte);
    }
    fputc('\n', stderr);
    fflush(stderr);
}

static int first_command(int count, int key) {
    (void)count;
    fprintf(stderr, "command_called=first\n");
    fprintf(stderr, "command_key=%d\n", key);
    fflush(stderr);
    rl_insert_text("AA");
    fputs("command_insert_hex=4141\n", stderr);
    fflush(stderr);
    return 0;
}

static int second_command(int count, int key) {
    (void)count;
    fprintf(stderr, "command_called=second\n");
    fprintf(stderr, "command_key=%d\n", key);
    fflush(stderr);
    rl_insert_text("BB");
    fputs("command_insert_hex=4242\n", stderr);
    fflush(stderr);
    return 0;
}

static int pre_input(void) {
    ++pre_input_calls;
    fprintf(stderr, "hook_called=%u\n", pre_input_calls);
    if (pre_input_calls == 1) {
        rl_set_keymap(second_map);
        fputs("set_keymap_called=1\n", stderr);
    }
    fprintf(stderr, "selected_is_second=%d\n", rl_get_keymap() == second_map);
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

    first_map = rl_make_keymap();
    second_map = rl_make_keymap();
    if (!first_map || !second_map) {
        fputs("could not allocate probe keymaps\n", stderr);
        return EXIT_FAILURE;
    }
    rl_set_keymap(first_map);
    if (rl_bind_key('a', first_command) != 0) {
        fputs("could not bind the first probe key\n", stderr);
        return EXIT_FAILURE;
    }
    rl_bind_key('\r', rl_newline);
    rl_bind_key('\n', rl_newline);
    rl_set_keymap(second_map);
    if (rl_bind_key('a', second_command) != 0) {
        fputs("could not bind the second probe key\n", stderr);
        return EXIT_FAILURE;
    }
    rl_bind_key('\r', rl_newline);
    rl_bind_key('\n', rl_newline);
    rl_set_keymap(first_map);
    fputs("probe_maps_ready=1\n", stderr);
    fflush(stderr);

    rl_pre_input_hook = pre_input;
    fputs("pre_input_installed=1\n", stderr);
    fflush(stderr);

    char *line = readline("hook> ");
    if (!line) {
        fputs("readline returned no first accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("first_accepted_hex", line);
    free(line);

    line = readline("hook> ");
    if (!line) {
        fputs("readline returned no second accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("second_accepted_hex", line);
    free(line);
    return EXIT_SUCCESS;
}
