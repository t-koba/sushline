/* Pipe redisplay-primitive controls and callback reports for pinned Readline 8.3.
 *
 * Pipe modes bracket one redisplay primitive inside a single hook and accept
 * the empty line with a stuffed LF: "{startup,preinput,idle}-" followed by
 * "clear" (rl_clear_visible_line), "onnewline" (rl_on_new_line), "crlf"
 * (rl_crlf), "forced" (rl_forced_update_display), or "noop" (no call). The
 * hook reports primitive_result=<ret> and primitive_done=1 on stderr. The
 * idle primitive runs on the first event-hook tick only.
 *
 * "redisplay-frames" installs a reporting rl_redisplay_function that emits
 * "frame=<prompt>|<line>" on stderr. The first pre-input hook call inserts
 * x, forces an update, switches the prompt to "Q> ", inserts x again, forces
 * again, and accepts with a stuffed LF.
 *
 * "callback-startup" reports startup_done=1 from the startup hook without
 * stuffing, then the event hook reports event_tick=<n> and stuffs LF on tick
 * 2. "callback-idle" skips the startup action and uses the same event hook.
 * Every mode reads a single "P> " line and reports "accepted=<hex>" in the
 * report_bytes style (empty for the stuffed-LF accept).
 */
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

typedef enum {
    PRIM_CLEAR,
    PRIM_ONNEWLINE,
    PRIM_CRLF,
    PRIM_FORCED,
    PRIM_NOOP
} primitive_t;

static primitive_t active_primitive = PRIM_NOOP;

static int run_primitive(void) {
    switch (active_primitive) {
    case PRIM_CLEAR:
        return rl_clear_visible_line();
    case PRIM_ONNEWLINE:
        return rl_on_new_line();
    case PRIM_CRLF:
        return rl_crlf();
    case PRIM_FORCED:
        return rl_forced_update_display();
    case PRIM_NOOP:
        return 0;
    }
    return 0;
}

static void report_bytes(const char *text) {
    for (const unsigned char *byte = (const unsigned char *)text; *byte; ++byte)
        fprintf(stderr, "%02x", (unsigned int)*byte);
    fputc('\n', stderr);
    fflush(stderr);
}

/* Pipe controls: run the primitive, report it, and accept via stuffed LF. */
static int pipe_hook(void) {
    int result = run_primitive();
    fprintf(stderr, "primitive_result=%d\nprimitive_done=1\n", result);
    fflush(stderr);
    rl_stuff_char('\n');
    return 0;
}

/* The idle primitive runs on the first event-hook tick only. */
static int pipe_event_hook(void) {
    rl_event_hook = NULL;
    return pipe_hook();
}

static void reporting_redisplay(void) {
    fprintf(stderr, "frame=%s|%s\n",
            rl_prompt != NULL ? rl_prompt : "",
            rl_line_buffer != NULL ? rl_line_buffer : "");
    fflush(stderr);
}

static unsigned frames_pre_input_calls;

static int frames_pre_input_hook(void) {
    if (++frames_pre_input_calls != 1)
        return 0;
    rl_insert_text("x");
    rl_forced_update_display();
    rl_prompt = "Q> ";
    rl_insert_text("x");
    rl_forced_update_display();
    rl_stuff_char('\n');
    return 0;
}

static int callback_startup_hook(void) {
    fputs("startup_done=1\n", stderr);
    fflush(stderr);
    return 0;
}

static unsigned callback_event_calls;

static int callback_event_hook(void) {
    ++callback_event_calls;
    fprintf(stderr, "event_tick=%u\n", callback_event_calls);
    fflush(stderr);
    if (callback_event_calls == 2)
        rl_stuff_char('\n');
    return 0;
}

static int install_pipe_mode(const char *mode) {
    const char *dash = strchr(mode, '-');
    const char *primitive;
    size_t placement_len;
    if (dash == NULL || strchr(dash + 1, '-') != NULL)
        return -1;
    placement_len = (size_t)(dash - mode);
    primitive = dash + 1;
    if (strcmp(primitive, "clear") == 0)
        active_primitive = PRIM_CLEAR;
    else if (strcmp(primitive, "onnewline") == 0)
        active_primitive = PRIM_ONNEWLINE;
    else if (strcmp(primitive, "crlf") == 0)
        active_primitive = PRIM_CRLF;
    else if (strcmp(primitive, "forced") == 0)
        active_primitive = PRIM_FORCED;
    else if (strcmp(primitive, "noop") == 0)
        active_primitive = PRIM_NOOP;
    else
        return -1;
    if (placement_len == strlen("startup") && memcmp(mode, "startup", placement_len) == 0)
        rl_startup_hook = pipe_hook;
    else if (placement_len == strlen("preinput") && memcmp(mode, "preinput", placement_len) == 0)
        rl_pre_input_hook = pipe_hook;
    else if (placement_len == strlen("idle") && memcmp(mode, "idle", placement_len) == 0)
        rl_event_hook = pipe_event_hook;
    else
        return -1;
    return 0;
}

int main(int argc, char **argv) {
    Dl_info library;
    char *line;
    if (rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library)) {
        fputs("Could not identify the loaded Readline 8.3 library\n", stderr);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "library=%s\n", library.dli_fname);
    fprintf(stderr, "header_version=0x%04x\n", RL_READLINE_VERSION);
    fprintf(stderr, "runtime_version=0x%04x\n", rl_readline_version);
    fflush(stderr);
    if (argc != 2)
        return EXIT_FAILURE;
    setlocale(LC_ALL, "");
    rl_initialize();
    if (strcmp(argv[1], "redisplay-frames") == 0) {
        rl_redisplay_function = reporting_redisplay;
        rl_pre_input_hook = frames_pre_input_hook;
    } else if (strcmp(argv[1], "callback-startup") == 0) {
        rl_redisplay_function = reporting_redisplay;
        rl_startup_hook = callback_startup_hook;
        rl_event_hook = callback_event_hook;
    } else if (strcmp(argv[1], "callback-idle") == 0) {
        rl_redisplay_function = reporting_redisplay;
        rl_event_hook = callback_event_hook;
    } else if (install_pipe_mode(argv[1]) != 0) {
        return EXIT_FAILURE;
    }
    line = readline("P> ");
    if (line == NULL) {
        fputs("readline returned no accepted line\n", stderr);
        return EXIT_FAILURE;
    }
    fputs("accepted=", stderr);
    report_bytes(line);
    free(line);
    return EXIT_SUCCESS;
}
