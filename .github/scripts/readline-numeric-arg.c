#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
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

static void emit(const char *tag, int count, int key) {
    fprintf(
        stderr,
        "record=%s:count=%d:key=%d:numeric=%d:explicit=%d\n",
        tag,
        count,
        key,
        rl_numeric_arg,
        rl_explicit_arg
    );
    fflush(stderr);
}

static int probe_single(int count, int key) {
    emit("single", count, key);
    return 0;
}

static int probe_prefix(int count, int key) {
    emit("prefix", count, key);
    return 0;
}

static int probe_inner(int count, int key) {
    emit("inner", count, key);
    return 0;
}

static int probe_outer(int count, int key) {
    emit("outer-before", count, key);
    rl_command_func_t *inner = rl_named_function("probe-inner");
    if (!inner) {
        fputs("nested lookup failed\n", stderr);
        return 1;
    }
    inner(count, key);
    emit("outer-after", count, key);
    return 0;
}

static int probe_readkey(int count, int key) {
    emit("readkey-before", count, key);
    int next = rl_read_key();
    emit("readkey-after", count, next);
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
    fflush(stderr);

    rl_add_defun("probe-single", probe_single, -1);
    rl_add_defun("probe-prefix", probe_prefix, -1);
    rl_add_defun("probe-inner", probe_inner, -1);
    rl_add_defun("probe-outer", probe_outer, -1);
    rl_add_defun("probe-readkey", probe_readkey, -1);
    if (rl_bind_keyseq("\\C-]", probe_single)) {
        fputs("Could not bind the single-key probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-xA", probe_prefix)) {
        fputs("Could not bind the prefix-sequence probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-^", probe_outer)) {
        fputs("Could not bind the nested-call probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-o", probe_readkey)) {
        fputs("Could not bind the read-key probe\n", stderr);
        return EXIT_FAILURE;
    }

    for (int i = 0; i < 10; ++i) {
        char *line = readline("NUMARG> ");
        if (!line) return EXIT_FAILURE;
        fputs("accepted=", stderr);
        report_bytes(line);
        free(line);
    }
    return EXIT_SUCCESS;
}
