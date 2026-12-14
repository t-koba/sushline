/* Startup replaces the first prompt and binds x to beginning-of-line.
 * In the separate pre-input case, Ctrl-A is harmless on an empty line
 * unless the hook binds it to the QQ marker. The driver records that
 * case without requiring a particular binding or redisplay outcome.
 * The stuff-startup mode queues B before the first read, S in the first
 * startup hook call, and P, Ctrl-A, >, CR, T, CR in the first pre-input
 * hook call, then reads twice. The stuff-idle mode queues B before the
 * read and I, Ctrl-A, >, CR, T, CR in the first event-hook call, then
 * reads twice. Later hook calls report nothing and queue nothing.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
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

/* Retire the editing hook before normal key dispatch; test rl_done alone otherwise. */
static int finish_on_event;

static int on_event(void) {
    if (!finish_on_event)
        rl_event_hook = NULL;
    int inserted = rl_insert_text("idle");
    int prompt = rl_set_prompt("event> ");
    int bound = rl_bind_key(0x01, marker_command);
    rl_redisplay();
    if (finish_on_event)
        rl_done = 1;
    fprintf(stderr, "event_insert=%d\nevent_prompt=%d\nevent_bind=%d\nevent_done=%d\n",
            inserted, prompt, bound, rl_done);
    fflush(stderr);
    return 0;
}

static int startup(void) {
    int prompt = rl_set_prompt("new> ");
    int bound = rl_bind_key('x', rl_beg_of_line);
    fprintf(stderr, "startup_prompt=%d\nstartup_bind=%d\n", prompt, bound);
    return 0;
}

static unsigned stuff_startup_calls = 0;
static unsigned stuff_pre_input_calls = 0;
static unsigned stuff_event_calls = 0;

static int stuff_startup(void) {
    if (++stuff_startup_calls != 1)
        return 0;
    report_hex("startup_line_hex", rl_line_buffer);
    fprintf(stderr, "startup_point=%d\n", rl_point);
    fflush(stderr);
    rl_stuff_char('S');
    return 0;
}

static int stuff_pre_input(void) {
    if (++stuff_pre_input_calls != 1)
        return 0;
    report_hex("preinput_line_hex", rl_line_buffer);
    fprintf(stderr, "preinput_point=%d\n", rl_point);
    fflush(stderr);
    rl_stuff_char('P');
    rl_stuff_char(0x01);
    rl_stuff_char('>');
    rl_stuff_char('\r');
    rl_stuff_char('T');
    rl_stuff_char('\r');
    fputs("preinput_stuffed=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int stuff_event(void) {
    if (++stuff_event_calls != 1)
        return 0;
    report_hex("event_line_hex", rl_line_buffer);
    fprintf(stderr, "event_point=%d\n", rl_point);
    fflush(stderr);
    rl_stuff_char('I');
    rl_stuff_char(0x01);
    rl_stuff_char('>');
    rl_stuff_char('\r');
    rl_stuff_char('T');
    rl_stuff_char('\r');
    fputs("event_stuffed=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int read_two_lines(void) {
    char *first = readline("probe> ");
    char *second = NULL;
    if (first)
        second = readline("probe> ");
    if (!first || !second) {
        if (first) {
            report_hex("accepted1_hex", first);
            free(first);
        }
        if (second) {
            report_hex("accepted2_hex", second);
            free(second);
        }
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("accepted1_hex", first);
    report_hex("accepted2_hex", second);
    free(first);
    free(second);
    return EXIT_SUCCESS;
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

    char *line;
    if (argc == 2 && strcmp(argv[1], "startup") == 0) {
        rl_startup_hook = startup;
        line = readline("old> ");
    } else if (argc == 2 && strcmp(argv[1], "stuff-startup") == 0) {
        rl_startup_hook = stuff_startup;
        rl_pre_input_hook = stuff_pre_input;
        rl_stuff_char('B');
        return read_two_lines();
    } else if (argc == 2 && strcmp(argv[1], "stuff-idle") == 0) {
        rl_event_hook = stuff_event;
        rl_stuff_char('B');
        return read_two_lines();
    } else if (argc == 2) {
        finish_on_event = strcmp(argv[1], "event-done") == 0;
        if (!finish_on_event && strcmp(argv[1], "event") != 0)
            return EXIT_FAILURE;
        rl_event_hook = on_event;
        line = readline("wait> ");
    } else {
        rl_pre_input_hook = pre_input;
        fputs("pre_input_installed=1\n", stderr);
        fflush(stderr);
        line = readline("hook> ");
    }
    if (!line) {
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    report_hex("accepted_hex", line);
    free(line);
    return EXIT_SUCCESS;
}
