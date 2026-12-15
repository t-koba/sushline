/* rl_ding and rl_do_undo returns and undo grouping in hooks and commands. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

static void print_hex(const char *label, const char *line) {
    fprintf(stderr, "[%s=", label);
    if (line)
        for (const unsigned char *p = (const unsigned char *)line; *p; p++)
            fprintf(stderr, "%02x", *p);
    fprintf(stderr, "]");
}

static int check_line(const char *label, const char *prompt, const char *expected) {
    char *line = readline(prompt);
    print_hex(label, line);
    int ok = line && strcmp(line, expected) == 0;
    free(line);
    if (!ok)
        fprintf(stderr, "[fail %s expected=%s]", label, expected);
    return ok ? 0 : EXIT_FAILURE;
}

static const char *buf(void) {
    return rl_line_buffer ? rl_line_buffer : "(null)";
}

static int startup_first(void) {
    int ding = rl_ding();
    fprintf(stderr, "[startup ding=%d line=%s point=%d mark=%d]", ding, buf(), rl_point, rl_mark);
    int undo0 = rl_do_undo();
    fprintf(stderr, "[startup undo0=%d line=%s point=%d]", undo0, buf(), rl_point);
    int ins = rl_insert_text("draft");
    int undo1 = rl_do_undo();
    fprintf(stderr, "[startup ins=%d undo1=%d line=%s point=%d]", ins, undo1, buf(), rl_point);
    rl_startup_hook = NULL;
    return 0;
}

static int pre_input_first(void) {
    int ins = rl_insert_text("draft");
    int ding = rl_ding();
    int undo = rl_do_undo();
    fprintf(stderr, "[preinput ins=%d ding=%d undo=%d line=%s point=%d]", ins, ding, undo, buf(), rl_point);
    rl_pre_input_hook = NULL;
    return 0;
}

static int visible_ding(void) {
    int ding = rl_ding();
    int ins = rl_insert_text("v");
    fprintf(stderr, "[visible ding=%d ins=%d line=%s point=%d]", ding, ins, buf(), rl_point);
    rl_startup_hook = NULL;
    return 0;
}

static int command_undo(int count, int key) {
    (void)count;
    (void)key;
    int ins = rl_insert_text("XY");
    int ding = rl_ding();
    int undo = rl_do_undo();
    fprintf(stderr, "[cmd ins=%d ding=%d undo=%d line=%s point=%d]", ins, ding, undo, buf(), rl_point);
    return 0;
}

static int command_group(int count, int key) {
    (void)count;
    (void)key;
    rl_insert_text("base");
    rl_begin_undo_group();
    rl_insert_text("AB");
    rl_insert_text("CD");
    rl_end_undo_group();
    rl_insert_text("tail");
    int undo1 = rl_do_undo();
    int undo2 = rl_do_undo();
    fprintf(stderr, "[group undo=%d,%d line=%s point=%d]", undo1, undo2, buf(), rl_point);
    return 0;
}

static int command_ungrouped(int count, int key) {
    (void)count;
    (void)key;
    rl_insert_text("base");
    rl_insert_text("AB");
    rl_insert_text("CD");
    rl_insert_text("tail");
    int undo1 = rl_do_undo();
    int undo2 = rl_do_undo();
    fprintf(stderr, "[ungroup undo=%d,%d line=%s point=%d]", undo1, undo2, buf(), rl_point);
    return 0;
}

static int startup_grouped(void) {
    int base = rl_insert_text("base");
    rl_begin_undo_group();
    int ab = rl_insert_text("AB");
    int cd = rl_insert_text("CD");
    rl_end_undo_group();
    int undo = rl_do_undo();
    fprintf(stderr, "[startup_group base=%d ab=%d cd=%d undo=%d line=%s point=%d]", base, ab, cd, undo, buf(), rl_point);
    rl_startup_hook = NULL;
    return 0;
}

static int startup_ungrouped(void) {
    int base = rl_insert_text("base");
    int ab = rl_insert_text("AB");
    int cd = rl_insert_text("CD");
    int undo = rl_do_undo();
    fprintf(stderr, "[startup_ungroup base=%d ab=%d cd=%d undo=%d line=%s point=%d]", base, ab, cd, undo, buf(), rl_point);
    rl_startup_hook = NULL;
    return 0;
}

static int preinput_grouped(void) {
    int base = rl_insert_text("base");
    rl_begin_undo_group();
    int ab = rl_insert_text("AB");
    int cd = rl_insert_text("CD");
    rl_end_undo_group();
    int undo = rl_do_undo();
    fprintf(stderr, "[preinput_group base=%d ab=%d cd=%d undo=%d line=%s point=%d]", base, ab, cd, undo, buf(), rl_point);
    rl_pre_input_hook = NULL;
    return 0;
}

static int preinput_ungrouped(void) {
    int base = rl_insert_text("base");
    int ab = rl_insert_text("AB");
    int cd = rl_insert_text("CD");
    int undo = rl_do_undo();
    fprintf(stderr, "[preinput_ungroup base=%d ab=%d cd=%d undo=%d line=%s point=%d]", base, ab, cd, undo, buf(), rl_point);
    rl_pre_input_hook = NULL;
    return 0;
}

static int event_grouped(void) {
    int base = rl_insert_text("base");
    rl_begin_undo_group();
    int ab = rl_insert_text("AB");
    int cd = rl_insert_text("CD");
    rl_end_undo_group();
    int undo = rl_do_undo();
    fprintf(stderr, "[event_group base=%d ab=%d cd=%d undo=%d line=%s point=%d]", base, ab, cd, undo, buf(), rl_point);
    rl_event_hook = NULL;
    rl_clear_timeout();
    return 0;
}

static int event_ungrouped(void) {
    int base = rl_insert_text("base");
    int ab = rl_insert_text("AB");
    int cd = rl_insert_text("CD");
    int undo = rl_do_undo();
    fprintf(stderr, "[event_ungroup base=%d ab=%d cd=%d undo=%d line=%s point=%d]", base, ab, cd, undo, buf(), rl_point);
    rl_event_hook = NULL;
    rl_clear_timeout();
    return 0;
}

static int event_first(void) {
    int ins = rl_insert_text("draft");
    int ding = rl_ding();
    int undo = rl_do_undo();
    fprintf(stderr, "[event ins=%d ding=%d undo=%d line=%s point=%d]", ins, ding, undo, buf(), rl_point);
    rl_event_hook = NULL;
    rl_clear_timeout();
    return 0;
}

int main(int argc, char **argv) {
    Dl_info library;
    if (argc != 2 || rl_readline_version != RL_READLINE_VERSION ||
        !dladdr((void *)readline, &library))
        return EXIT_FAILURE;
    char *path = realpath(library.dli_fname, NULL);
    if (!path || strcmp(path, argv[1]))
        return EXIT_FAILURE;
    free(path);
    rl_initialize();
    if (rl_variable_bind("bell-style", "audible"))
        return EXIT_FAILURE;
    if (rl_bind_key(0x0e, command_undo) || rl_bind_key(0x10, command_group) ||
        rl_bind_key(0x12, command_ungrouped))
        return EXIT_FAILURE;

    rl_startup_hook = startup_first;
    if (check_line("line1", "s> ", ""))
        return EXIT_FAILURE;

    rl_pre_input_hook = pre_input_first;
    if (check_line("line2", "p> ", ""))
        return EXIT_FAILURE;

    if (check_line("line3", "c> ", "ab"))
        return EXIT_FAILURE;

    if (check_line("line4", "g> ", "base"))
        return EXIT_FAILURE;

    if (rl_variable_bind("bell-style", "visible"))
        return EXIT_FAILURE;
    rl_startup_hook = visible_ding;
    if (check_line("line5", "v> ", "v"))
        return EXIT_FAILURE;

    if (rl_variable_bind("bell-style", "audible"))
        return EXIT_FAILURE;
    rl_event_hook = event_first;
    rl_set_timeout(0, 300000);
    if (check_line("line6", "e> ", ""))
        return EXIT_FAILURE;

    if (check_line("line7", "u> ", "baseAB"))
        return EXIT_FAILURE;

    rl_startup_hook = startup_grouped;
    if (check_line("line8", "s8> ", "base"))
        return EXIT_FAILURE;

    rl_startup_hook = startup_ungrouped;
    if (check_line("line9", "s9> ", "baseAB"))
        return EXIT_FAILURE;

    rl_pre_input_hook = preinput_grouped;
    if (check_line("line10", "p10> ", "base"))
        return EXIT_FAILURE;

    rl_pre_input_hook = preinput_ungrouped;
    if (check_line("line11", "p11> ", "baseAB"))
        return EXIT_FAILURE;

    rl_event_hook = event_grouped;
    rl_set_timeout(0, 300000);
    if (check_line("line12", "e12> ", "base"))
        return EXIT_FAILURE;

    rl_event_hook = event_ungrouped;
    rl_set_timeout(0, 300000);
    if (check_line("line13", "e13> ", "baseAB"))
        return EXIT_FAILURE;

    fputs("[done]", stderr);
    return EXIT_SUCCESS;
}
