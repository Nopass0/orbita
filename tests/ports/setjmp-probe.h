#ifndef ORBITA_SETJMP_PROBE_H
#define ORBITA_SETJMP_PROBE_H
#include <setjmp.h>
#include <signal.h>
#include <string.h>

static int signal_hits;
static void count_signal(int signo) {
    if (signo == SIGINT) ++signal_hits;
}

/* Exercise non-local jumps and the synchronous signal table. */
static int setjmp_probe(void) {
    jmp_buf outer;
    volatile int marker = 0;
    switch (setjmp(outer)) {
        case 0:
            marker = 7;
            longjmp(outer, 42);
        case 42:
            break;
        default:
            return 0;
    }
    if (marker != 7) return 0;
    jmp_buf inner;
    volatile int resumed = 0;
    if (setjmp(inner) == 0) longjmp(inner, 0);
    resumed = 1;
    if (!resumed) return 0;
    if (signal_hits != 0 || signal(SIGINT, count_signal) == SIG_ERR) return 0;
    if (raise(SIGINT) != 0 || signal_hits != 1) return 0;
    if (signal(SIGINT, SIG_IGN) == SIG_ERR || raise(SIGINT) != 0 || signal_hits != 1) return 0;
    if (signal(SIGINT, SIG_DFL) == SIG_ERR) return 0;
    if (signal(-1, SIG_IGN) != SIG_ERR || raise(-1) != -1) return 0;
    return 1;
}
#endif
