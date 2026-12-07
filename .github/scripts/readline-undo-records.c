#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

#define MAX_RECORDS 64
#define MAX_TEXT_BYTES 256
#define MAX_LINE_BYTES 256

static const char *what_name(enum undo_code what) {
    switch (what) {
    case UNDO_DELETE:
        return "DELETE";
    case UNDO_INSERT:
        return "INSERT";
    case UNDO_BEGIN:
        return "BEGIN";
    case UNDO_END:
        return "END";
    default:
        return "UNKNOWN";
    }
}

static void print_hex(const char *bytes, size_t length) {
    for (size_t i = 0; i < length; ++i)
        fprintf(stderr, "%02x", (unsigned int)(unsigned char)bytes[i]);
}

static int dump_list(const char *stage) {
    int count = 0;
    for (UNDO_LIST *entry = rl_undo_list; entry; entry = entry->next) {
        ++count;
        if (count > MAX_RECORDS) {
            fputs("too many undo records\n", stderr);
            return 1;
        }
    }
    fprintf(stderr, "stage=%s\nrecords=%d\n", stage, count);
    int index = 0;
    for (UNDO_LIST *entry = rl_undo_list; entry; entry = entry->next, ++index) {
        size_t text_length = entry->text ? strlen(entry->text) : 0;
        if (text_length > MAX_TEXT_BYTES) {
            fputs("undo text too long\n", stderr);
            return 1;
        }
        fprintf(
            stderr,
            "record=%d:what=%s:start=%d:end=%d:text_hex=",
            index,
            what_name(entry->what),
            entry->start,
            entry->end
        );
        if (entry->text)
            print_hex(entry->text, text_length);
        fprintf(stderr, ":text_length=%zu\n", text_length);
    }
    fflush(stderr);
    return 0;
}

static int dump_result(void) {
    size_t length = rl_line_buffer ? strlen(rl_line_buffer) : 0;
    if (length > MAX_LINE_BYTES) {
        fputs("result line too long\n", stderr);
        return 1;
    }
    fputs("result_hex=", stderr);
    if (rl_line_buffer)
        print_hex(rl_line_buffer, length);
    fputc('\n', stderr);
    fprintf(stderr, "result_length=%zu\n", length);
    fflush(stderr);
    return 0;
}

static void report_accepted(const char *line) {
    size_t length = strlen(line);
    fputs("accepted_hex=", stderr);
    print_hex(line, length);
    fputc('\n', stderr);
    fprintf(stderr, "accepted_length=%zu\n", length);
    fflush(stderr);
}

static int cmd_delete(int count, int key) {
    (void)count;
    (void)key;
    rl_replace_line("", 1);
    rl_replace_line("aXb", 1);
    if (rl_end != 3) {
        fputs("delete setup did not produce aXb\n", stderr);
        return 1;
    }
    memmove(rl_line_buffer + 1, rl_line_buffer + 2, (size_t)(rl_end - 2 + 1));
    rl_end = 2;
    rl_point = 1;
    char *deleted = strdup("X");
    if (!deleted)
        return 1;
    rl_add_undo(UNDO_DELETE, 1, 2, deleted);
    if (dump_list("delete-created") || dump_result())
        return 1;
    int undo_result = rl_do_undo();
    fprintf(stderr, "undo_result=%d\n", undo_result);
    if (dump_list("delete-undone") || dump_result())
        return 1;
    fputs("complete=delete\n", stderr);
    fflush(stderr);
    return 0;
}

static int cmd_insert(int count, int key) {
    (void)count;
    (void)key;
    rl_replace_line("", 1);
    rl_replace_line("ab", 1);
    if (rl_end != 2) {
        fputs("insert setup did not produce ab\n", stderr);
        return 1;
    }
    rl_extend_line_buffer(32);
    memmove(rl_line_buffer + 2, rl_line_buffer + 1, (size_t)(rl_end - 1 + 1));
    rl_line_buffer[1] = 'X';
    rl_end = 3;
    rl_point = 2;
    rl_add_undo(UNDO_INSERT, 1, 2, NULL);
    if (dump_list("insert-created") || dump_result())
        return 1;
    int undo_result = rl_do_undo();
    fprintf(stderr, "undo_result=%d\n", undo_result);
    if (dump_list("insert-undone") || dump_result())
        return 1;
    fputs("complete=insert\n", stderr);
    fflush(stderr);
    return 0;
}

static int cmd_standalone_delete(int count, int key) {
    (void)count;
    (void)key;
    rl_replace_line("", 1);
    rl_replace_line("ab", 1);
    if (rl_end != 2) {
        fputs("standalone delete setup did not produce ab\n", stderr);
        return 1;
    }
    rl_point = 1;
    char *deleted = strdup("X");
    if (!deleted)
        return 1;
    rl_add_undo(UNDO_DELETE, 1, 2, deleted);
    if (dump_list("standalone-delete-created") || dump_result())
        return 1;
    fprintf(stderr, "point=%d\n", rl_point);
    int undo_result = rl_do_undo();
    fprintf(stderr, "undo_result=%d\n", undo_result);
    if (dump_list("standalone-delete-undone") || dump_result())
        return 1;
    fprintf(stderr, "point=%d\n", rl_point);
    fputs("complete=standalone-delete\n", stderr);
    fflush(stderr);
    return 0;
}

static int cmd_standalone_insert(int count, int key) {
    (void)count;
    (void)key;
    rl_replace_line("", 1);
    rl_replace_line("aXb", 1);
    if (rl_end != 3) {
        fputs("standalone insert setup did not produce aXb\n", stderr);
        return 1;
    }
    rl_point = 2;
    rl_add_undo(UNDO_INSERT, 1, 2, NULL);
    if (dump_list("standalone-insert-created") || dump_result())
        return 1;
    fprintf(stderr, "point=%d\n", rl_point);
    int undo_result = rl_do_undo();
    fprintf(stderr, "undo_result=%d\n", undo_result);
    if (dump_list("standalone-insert-undone") || dump_result())
        return 1;
    fprintf(stderr, "point=%d\n", rl_point);
    fputs("complete=standalone-insert\n", stderr);
    fflush(stderr);
    return 0;
}

static int cmd_group(int count, int key) {
    (void)count;
    (void)key;
    rl_replace_line("", 1);
    rl_replace_line("ab", 1);
    if (rl_end != 2) {
        fputs("group setup did not produce ab\n", stderr);
        return 1;
    }
    rl_extend_line_buffer(32);
    if (rl_begin_undo_group())
        return 1;
    rl_line_buffer[2] = 'X';
    rl_line_buffer[3] = '\0';
    rl_end = 3;
    rl_point = 3;
    rl_add_undo(UNDO_INSERT, 2, 3, NULL);
    rl_line_buffer[3] = 'Y';
    rl_line_buffer[4] = '\0';
    rl_end = 4;
    rl_point = 4;
    rl_add_undo(UNDO_INSERT, 3, 4, NULL);
    if (rl_end_undo_group())
        return 1;
    if (dump_list("group-created") || dump_result())
        return 1;
    int undo_result = rl_do_undo();
    fprintf(stderr, "undo_result=%d\n", undo_result);
    if (dump_list("group-undone") || dump_result())
        return 1;
    fputs("complete=group\n", stderr);
    fflush(stderr);
    return 0;
}

static int cmd_editor(int count, int key) {
    (void)count;
    (void)key;
    if (dump_list("editor-generated") || dump_result())
        return 1;
    if (rl_end < 1 || rl_line_buffer[0] != 'a') {
        fputs("editor setup did not start with abc\n", stderr);
        return 1;
    }
    memmove(rl_line_buffer, rl_line_buffer + 1, (size_t)rl_end);
    rl_end -= 1;
    if (rl_point > 0)
        rl_point -= 1;
    char *deleted = strdup("a");
    if (!deleted)
        return 1;
    // Preserve the editor-generated records under this application-supplied
    // data record so one rl_do_undo observes how the two stacks interact.
    rl_add_undo(UNDO_DELETE, 0, 1, deleted);
    if (dump_list("editor-mixed-created") || dump_result())
        return 1;
    int undo_result = rl_do_undo();
    fprintf(stderr, "undo_result=%d\n", undo_result);
    if (dump_list("editor-mixed-undone") || dump_result())
        return 1;
    fputs("complete=editor\n", stderr);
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
    fprintf(
        stderr,
        "readline_release=%d.%d\n",
        rl_readline_version >> 8,
        rl_readline_version & 0xff
    );
    fflush(stderr);

    if (rl_bind_keyseq("\\C-]", cmd_delete)) {
        fputs("Could not bind the delete probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-^", cmd_insert)) {
        fputs("Could not bind the insert probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-x\\C-]", cmd_standalone_delete)) {
        fputs("Could not bind the standalone delete probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-x\\C-^", cmd_standalone_insert)) {
        fputs("Could not bind the standalone insert probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-o", cmd_group)) {
        fputs("Could not bind the group probe\n", stderr);
        return EXIT_FAILURE;
    }
    if (rl_bind_keyseq("\\C-t", cmd_editor)) {
        fputs("Could not bind the editor probe\n", stderr);
        return EXIT_FAILURE;
    }

    for (int i = 0; i < 6; ++i) {
        char *line = readline("UNDO> ");
        if (!line)
            return EXIT_FAILURE;
        report_accepted(line);
        free(line);
    }
    return EXIT_SUCCESS;
}
