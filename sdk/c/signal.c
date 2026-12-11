#include "signal.h"

#include "stdlib.h"

/* Bounded, single-threaded handler table. BSS zero means an unused slot with
 * SIG_DFL, because every supported signal number is positive. */
enum { ORB_SIGNAL_SLOTS = 8 };

struct orb_signal_slot {
    int signo;
    void (*handler)(int);
};

static struct orb_signal_slot slots[ORB_SIGNAL_SLOTS];

static int supported_signal(int signo) {
    switch (signo) {
        case SIGINT:
        case SIGILL:
        case SIGABRT:
        case SIGFPE:
        case SIGSEGV:
        case SIGTERM:
            return 1;
        default:
            return 0;
    }
}

/* Find signo's slot, optionally creating it with the default action. */
static struct orb_signal_slot *slot_for(int signo, int allocate) {
    struct orb_signal_slot *empty = NULL;
    for (int i = 0; i < ORB_SIGNAL_SLOTS; ++i) {
        if (slots[i].signo == signo) return &slots[i];
        if (slots[i].signo == 0 && empty == NULL) empty = &slots[i];
    }
    if (!allocate || empty == NULL) return NULL;
    empty->signo = signo;
    empty->handler = SIG_DFL;
    return empty;
}

void (*signal(int signo, void (*handler)(int)))(int) {
    if (!supported_signal(signo) || handler == SIG_ERR) return SIG_ERR;
    struct orb_signal_slot *slot = slot_for(signo, 1);
    if (slot == NULL) return SIG_ERR;
    void (*previous)(int) = slot->handler;
    slot->handler = handler;
    return previous;
}

int raise(int signo) {
    if (!supported_signal(signo)) return -1;
    struct orb_signal_slot *slot = slot_for(signo, 0);
    void (*handler)(int) = slot == NULL ? SIG_DFL : slot->handler;
    if (handler == SIG_IGN) return 0;
    /* There is no asynchronous delivery, so every default action is an
     * immediate abnormal termination with the conventional SIGABRT status. */
    if (handler == SIG_DFL) abort();
    handler(signo);
    return 0;
}
