/* Bounded probe for rl_signal_event_hook on SIGWINCH/SIGINT in pinned GNU Readline 8.3.
 *
 * Pinned measurement: each process tests exactly one controlled signal while
 * readline() is active and records whether rl_signal_event_hook fires. The
 * driver runs SIGWINCH and SIGINT in separate bounded PTY child processes so
 * prior handler state cannot leak. No callback cadence, redisplay,
 * terminal-resize, Bash, or public-C-ABI claim is made here; the report
 * carries the observed counts for inspection.
 *
 * Signal safety: the signal handler and rl_signal_event_hook touch only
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
static volatile sig_atomic_t signal_count;
static volatile sig_atomic_t signal_signo;
static volatile sig_atomic_t hook_count;
static volatile sig_atomic_t hook_signo;

/* Normal event-loop state: touched only from rl_event_hook or main. */
static volatile sig_atomic_t expected_signo = SIGWINCH;
static int ready_reported;
static int observed_reported;
static unsigned idle_after_signal;

static void on_signal(int signo) {
    ++signal_count;
    signal_signo = signo;
}

static int on_signal_event(void) {
    ++hook_count;
    hook_signo = signal_signo != 0 ? signal_signo : expected_signo;
    return 0;
}

static int on_idle(void) {
    if (!ready_reported) {
        ready_reported = 1;
        fputs("ready=1\n", stderr);
        fflush(stderr);
    }
    if ((signal_count != 0 || hook_count != 0) && !observed_reported) {
        ++idle_after_signal;
        /* Bounded grace for the signal hook: finish once it has fired or
         * after a few idle ticks so absence is the recorded outcome. */
        if (hook_count != 0 || idle_after_signal >= 5) {
            observed_reported = 1;
            fprintf(stderr, "observed_signal_count=%d\n", (int)signal_count);
            fprintf(stderr, "observed_signal_number=%d\n", (int)signal_signo);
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

int main(int argc, char *argv[]) {
    const char *wanted = argc > 1 ? argv[1] : "SIGWINCH";
    if (strcmp(wanted, "SIGWINCH") == 0) {
        expected_signo = SIGWINCH;
    } else if (strcmp(wanted, "SIGINT") == 0) {
        expected_signo = SIGINT;
    } else {
        fputs("Unknown signal under test\n", stderr);
        return EXIT_FAILURE;
    }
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
    /* Safe custom handler installed before readline() for the one signal
     * under test. For SIGINT this replaces the default terminate action so
     * the controlled delivery is an observation, not a kill. */
    action.sa_handler = on_signal;
    sigemptyset(&action.sa_mask);
    if (sigaction(expected_signo, &action, NULL) != 0) {
        fprintf(stderr, "Could not install the %s handler\n", wanted);
        return EXIT_FAILURE;
    }
    fprintf(stderr, "tested_signal=%s\n", wanted);
    fprintf(stderr, "tested_signal_number=%d\n", expected_signo);
    fflush(stderr);
    rl_signal_event_hook = on_signal_event;
    rl_event_hook = on_idle;
    fprintf(stderr, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    fflush(stderr);

    char *line = readline("signal> ");
    if (!observed_reported) {
        /* readline() returned before the idle grace reported the signal.
         * Capture the counters in normal context; they may be zero. */
        observed_reported = 1;
        fprintf(stderr, "observed_signal_count=%d\n", (int)signal_count);
        fprintf(stderr, "observed_signal_number=%d\n", (int)signal_signo);
        fprintf(stderr, "observed_hook_count=%d\n", (int)hook_count);
        fprintf(stderr, "observed_hook_signal=%d\n", (int)hook_signo);
        fputs("observed=1\n", stderr);
        fflush(stderr);
    }
    if (!line) {
        fputs("result_null=1\n", stderr);
        fflush(stderr);
    } else {
        report_hex("result_hex", line);
        fprintf(stderr, "result_len=%zu\n", strlen(line));
        fflush(stderr);
        free(line);
    }
    fprintf(stderr, "signal_count=%d\n", (int)signal_count);
    fprintf(stderr, "signal_number=%d\n", (int)signal_signo);
    fprintf(stderr, "hook_count=%d\n", (int)hook_count);
    fprintf(stderr, "hook_signal=%d\n", (int)hook_signo);
    fputs("done\n", stderr);
    fflush(stderr);
    return EXIT_SUCCESS;
}
