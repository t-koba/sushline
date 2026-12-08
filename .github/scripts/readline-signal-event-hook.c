/* Bounded probe for rl_signal_event_hook on SIGWINCH in pinned GNU Readline 8.3.
 *
 * First pinned measurement only: send one controlled SIGWINCH while readline()
 * is active and record whether rl_signal_event_hook fires. No callback
 * cadence, redisplay, terminal-resize, Bash, or public-C-ABI claim is made
 * here; the report carries the observed counts for inspection.
 *
 * Signal safety: the SIGWINCH handler and rl_signal_event_hook touch only
 * volatile sig_atomic_t state. All formatted output runs in normal event-loop
 * context (rl_event_hook) or after readline() returns, never in signal
 * context.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <locale.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/readline.h>

#if RL_READLINE_VERSION != 0x0803
#error The probe requires Readline 8.3 headers
#endif

/* Signal-safe state: async-signal-safe handlers touch only these. */
static volatile sig_atomic_t winch_count;
static volatile sig_atomic_t winch_signo;
static volatile sig_atomic_t hook_count;
static volatile sig_atomic_t hook_signo;

/* Normal event-loop state: touched only from rl_event_hook or main. */
static int ready_reported;
static int observed_reported;
static unsigned idle_after_winch;

static void on_winch(int signo) {
    ++winch_count;
    winch_signo = signo;
}

static int on_signal_event(void) {
    ++hook_count;
    hook_signo = winch_signo != 0 ? winch_signo : SIGWINCH;
    return 0;
}

static int on_idle(void) {
    if (!ready_reported) {
        ready_reported = 1;
        fputs("ready=1\n", stderr);
        fflush(stderr);
    }
    if (winch_count != 0 && !observed_reported) {
        ++idle_after_winch;
        /* Bounded grace for the signal hook: finish once it has fired or
         * after a few idle ticks so absence is the recorded outcome. */
        if (hook_count != 0 || idle_after_winch >= 5) {
            observed_reported = 1;
            fprintf(stderr, "observed_signal_count=%d\n", (int)winch_count);
            fprintf(stderr, "observed_signal_number=%d\n", (int)winch_signo);
            fprintf(stderr, "observed_hook_count=%d\n", (int)hook_count);
            fprintf(stderr, "observed_hook_signal=%d\n", (int)hook_signo);
            fputs("observed=1\n", stderr);
            fflush(stderr);
            rl_done = 1;
        }
    }
    return 0;
}

static void report_hex(const char *name, const char *text) {
    fprintf(stderr, "%s=", name);
    if (text) {
        for (const unsigned char *byte = (const unsigned char *)text; *byte; ++byte)
            fprintf(stderr, "%02x", (unsigned int)*byte);
    }
    fputc('\n', stderr);
    fflush(stderr);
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

    if (setlocale(LC_CTYPE, "") == NULL) {
        fputs("Could not activate the LC_CTYPE locale\n", stderr);
        return EXIT_FAILURE;
    }
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_handler = on_winch;
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGWINCH, &action, NULL) != 0) {
        fputs("Could not install the SIGWINCH handler\n", stderr);
        return EXIT_FAILURE;
    }
    rl_signal_event_hook = on_signal_event;
    rl_event_hook = on_idle;
    fprintf(stderr, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    fflush(stderr);

    char *line = readline("signal> ");
    if (!line) {
        fputs("result_null=1\n", stderr);
        fflush(stderr);
    } else {
        report_hex("result_hex", line);
        fprintf(stderr, "result_len=%zu\n", strlen(line));
        fflush(stderr);
        free(line);
    }
    fprintf(stderr, "signal_count=%d\n", (int)winch_count);
    fprintf(stderr, "signal_number=%d\n", (int)winch_signo);
    fprintf(stderr, "hook_count=%d\n", (int)hook_count);
    fprintf(stderr, "hook_signal=%d\n", (int)hook_signo);
    fputs("done\n", stderr);
    fflush(stderr);
    return EXIT_SUCCESS;
}
