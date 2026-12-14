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

static void hook_setup_line(void) {
    rl_insert_text("ab");
    rl_point = 1;
    fprintf(stderr, "setup_point=%d\n", rl_point);
    fflush(stderr);
}

static void hook_stuff_accept(void) {
    rl_stuff_char('X');
    rl_stuff_char('\r');
}

static int hook_msg_startup(void) {
    hook_setup_line();
    rl_message("MSG> ");
    fputs("startup_called=1\n", stderr);
    fflush(stderr);
    hook_stuff_accept();
    return 0;
}

static int hook_preinput_done = 0;

static int hook_msg_preinput(void) {
    if (hook_preinput_done)
        return 0;
    hook_preinput_done = 1;
    hook_setup_line();
    rl_message("MSG> ");
    fputs("preinput_called=1\n", stderr);
    fflush(stderr);
    hook_stuff_accept();
    return 0;
}

static int hook_idle_setup(void) {
    hook_setup_line();
    fputs("startup_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int hook_event_ticks = 0;

static int hook_event_msg_idle(void) {
    hook_event_ticks++;
    fprintf(stderr, "event_tick=%d\n", hook_event_ticks);
    fflush(stderr);
    if (hook_event_ticks != 1)
        return 0;
    rl_message("MSG> ");
    fputs("event_messaged=1\n", stderr);
    fflush(stderr);
    hook_stuff_accept();
    return 0;
}

static int hook_startup_with_message(void) {
    hook_setup_line();
    rl_message("MSG> ");
    fputs("startup_called=1\n", stderr);
    fflush(stderr);
    return 0;
}

static int hook_preinput_clear(void) {
    if (hook_preinput_done)
        return 0;
    hook_preinput_done = 1;
    rl_clear_message();
    fputs("preinput_called=1\n", stderr);
    fflush(stderr);
    hook_stuff_accept();
    return 0;
}

static int hook_event_clear_idle(void) {
    hook_event_ticks++;
    fprintf(stderr, "event_tick=%d\n", hook_event_ticks);
    fflush(stderr);
    if (hook_event_ticks == 1) {
        fputs("event_tick1_nop=1\n", stderr);
        fflush(stderr);
        return 0;
    }
    if (hook_event_ticks != 2)
        return 0;
    rl_clear_message();
    fputs("event_cleared=1\n", stderr);
    fflush(stderr);
    hook_stuff_accept();
    return 0;
}

static int hook_mode_is(const char *mode, const char *name) {
    return strcmp(mode, name) == 0;
}

int main(int argc, char **argv) {
    int multiline = argc == 2 && strcmp(argv[1], "--multiline") == 0;
    int invalid_prompt = argc == 2 && strcmp(argv[1], "--invalid-prompt") == 0;
    int hook_mode = argc == 2 && (hook_mode_is(argv[1], "msg-startup")
        || hook_mode_is(argv[1], "msg-preinput") || hook_mode_is(argv[1], "msg-idle")
        || hook_mode_is(argv[1], "clear-preinput") || hook_mode_is(argv[1], "clear-idle"));
    if (argc > 2 || (argc == 2 && !multiline && !invalid_prompt && !hook_mode)) {
        fputs("Usage: probe [--multiline|--invalid-prompt|msg-startup|msg-preinput|msg-idle|clear-preinput|clear-idle]\n", stderr);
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
    if (hook_mode) {
        if (hook_mode_is(argv[1], "msg-startup"))
            rl_startup_hook = hook_msg_startup;
        else if (hook_mode_is(argv[1], "msg-preinput"))
            rl_pre_input_hook = hook_msg_preinput;
        else if (hook_mode_is(argv[1], "msg-idle")) {
            rl_startup_hook = hook_idle_setup;
            rl_event_hook = hook_event_msg_idle;
        } else if (hook_mode_is(argv[1], "clear-preinput")) {
            rl_startup_hook = hook_startup_with_message;
            rl_pre_input_hook = hook_preinput_clear;
        } else {
            rl_startup_hook = hook_startup_with_message;
            rl_event_hook = hook_event_clear_idle;
        }
        char *hook_line = readline("P> ");
        if (!hook_line)
            return EXIT_FAILURE;
        fputs("accepted_hex=", stderr);
        report_bytes(hook_line);
        free(hook_line);
        return EXIT_SUCCESS;
    }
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
