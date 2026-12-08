/* Line-outcome-neutral pre-input-hook probe for pinned GNU Readline 8.3.
 *
 * The probe installs rl_pre_input_hook before the first readline() call.
 * The hook attempts to bind Ctrl-A (0x01) to marker_command and changes the
 * active prompt with rl_set_prompt. Ctrl-A is beginning-of-line under the
 * default emacs map, a safe no-op on an empty line, so a first keystroke of
 * Ctrl-A is harmless when the binding has not
 * taken effect before first dispatch. When the binding has taken effect,
 * the same keystroke dispatches marker_command, which inserts "QQ".
 *
 * The C probe itself never fails on a missing hook, bind, command, or
 * prompt-set outcome: it always reports library identity and versions,
 * optionally reports hook/bind/command/prompt markers when they occur, and
 * always reports the accepted line. The Python driver treats those markers
 * as optional evidence and fails only on setup, linkage, identity, PTY,
 * child, or required version/acceptance capture problems.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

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

static int marker_command(int count, int key) {
    (void)count;
    fprintf(stderr, "command_called=1\n");
    fprintf(stderr, "command_key=%d\n", key);
    fflush(stderr);
    rl_insert_text("QQ");
    fputs("command_insert_hex=5151\n", stderr);
    fflush(stderr);
    return 0;
}

static int pre_input(void) {
    ++pre_input_calls;
    fprintf(stderr, "hook_called=%u\n", pre_input_calls);
    fflush(stderr);
    /* Ctrl-A is a safe no-op on an empty line when left at its default. */
    int bound = rl_bind_key(0x01, marker_command);
    fprintf(stderr, "bind_result=%d\n", bound);
    fflush(stderr);
    int prompt_result = rl_set_prompt("pre-input> ");
    fprintf(stderr, "prompt_set_result=%d\n", prompt_result);
    fflush(stderr);
    report_hex("prompt_after_set_hex", rl_prompt);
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

    rl_pre_input_hook = pre_input;
    fputs("pre_input_installed=1\n", stderr);
    fflush(stderr);

    char *line = readline("hook> ");
    if (!line) {
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("accepted_hex", line);
    free(line);
    return EXIT_SUCCESS;
}
