/* Synchronous POSIX signal handling for the single-address-space SDK.
 *
 * There are no asynchronous interrupts: raise()/kill() run the action in the
 * caller's context. Blocked signals are kept pending and drained when the
 * mask changes. Default actions terminate through abort() except SIGCHLD. */
#include "signal.h"

#include "errno.h"
#include "stdlib.h"
#include "unistd.h"

extern uint64_t orb_std_millis(void);
extern thrd_t thrd_current(void) __attribute__((weak));

static uint64_t alarm_deadline_ms;

static void (*handlers[NSIG])(int);
static sigset_t handler_masks[NSIG];
static int handler_flags[NSIG];
static sigset_t blocked_mask;
static sigset_t pending_mask;
static unsigned delivery_count;

static int catchable(int signo) {
    switch (signo) {
        case SIGHUP: case SIGINT: case SIGQUIT: case SIGILL: case SIGTRAP:
        case SIGABRT: case SIGBUS: case SIGFPE: case SIGUSR1: case SIGSEGV:
        case SIGUSR2: case SIGPIPE: case SIGALRM: case SIGTERM: case SIGCHLD:
        case SIGWINCH:
            return 1;
        default:
            return 0;
    }
}

static int default_ignored(int signo) {
    return signo == SIGCHLD || signo == SIGWINCH;
}

static sigset_t bit_of(int signo) {
    return (sigset_t)1 << (signo - 1);
}

static void drain_pending(void);

static void deliver(int signo) {
    void (*handler)(int) = handlers[signo];
    if (handler == SIG_IGN) return;
    if (handler == SIG_DFL || handler == NULL) {
        if (default_ignored(signo)) return;
        abort();
    }
    const sigset_t saved = blocked_mask;
    if ((handler_flags[signo] & SA_NODEFER) == 0) {
        blocked_mask |= bit_of(signo);
    }
    blocked_mask |= handler_masks[signo];
    if ((handler_flags[signo] & SA_RESETHAND) != 0) {
        handlers[signo] = SIG_DFL;
        handler_masks[signo] = 0;
        handler_flags[signo] = 0;
    }
    ++delivery_count;
    handler(signo);
    blocked_mask = saved;
    drain_pending();
}

static void drain_pending(void) {
    for (int signo = 1; signo < NSIG; ++signo) {
        const sigset_t bit = bit_of(signo);
        if ((pending_mask & bit) != 0 && (blocked_mask & bit) == 0) {
            pending_mask &= ~bit;
            deliver(signo);
        }
    }
}

static int queue_signal(int signo) {
    const sigset_t bit = bit_of(signo);
    if ((blocked_mask & bit) != 0) {
        pending_mask |= bit;
        return 0;
    }
    deliver(signo);
    return 0;
}

int sigemptyset(sigset_t *set) {
    if (set == NULL) {
        errno = EINVAL;
        return -1;
    }
    *set = 0;
    return 0;
}

int sigfillset(sigset_t *set) {
    if (set == NULL) {
        errno = EINVAL;
        return -1;
    }
    *set = ~(sigset_t)0;
    return 0;
}

int sigaddset(sigset_t *set, int signo) {
    if (set == NULL || signo < 1 || signo >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    *set |= bit_of(signo);
    return 0;
}

int sigdelset(sigset_t *set, int signo) {
    if (set == NULL || signo < 1 || signo >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    *set &= ~bit_of(signo);
    return 0;
}

int sigismember(const sigset_t *set, int signo) {
    if (set == NULL || signo < 1 || signo >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    return (*set & bit_of(signo)) != 0;
}

int sigpending(sigset_t *set) {
    if (set == NULL) {
        errno = EINVAL;
        return -1;
    }
    *set = pending_mask;
    return 0;
}

int sigaction(int signo, const struct sigaction *action,
              struct sigaction *old_action) {
    if (!catchable(signo)) {
        errno = EINVAL;
        return -1;
    }
    if (old_action != NULL) {
        old_action->sa_handler = handlers[signo];
        old_action->sa_mask = handler_masks[signo];
        old_action->sa_flags = handler_flags[signo];
    }
    if (action != NULL) {
        if (action->sa_handler == SIG_ERR) {
            errno = EINVAL;
            return -1;
        }
        handlers[signo] = action->sa_handler;
        handler_masks[signo] = action->sa_mask;
        handler_flags[signo] = action->sa_flags;
    }
    return 0;
}

int sigprocmask(int how, const sigset_t *set, sigset_t *old_set) {
    if (how != SIG_BLOCK && how != SIG_UNBLOCK && how != SIG_SETMASK) {
        errno = EINVAL;
        return -1;
    }
    if (old_set != NULL) *old_set = blocked_mask;
    if (set != NULL) {
        sigset_t requested = *set;
        requested &= ~bit_of(SIGKILL);
        requested &= ~bit_of(SIGSTOP);
        if (how == SIG_BLOCK) {
            blocked_mask |= requested;
        } else if (how == SIG_UNBLOCK) {
            blocked_mask &= ~requested;
        } else {
            blocked_mask = requested;
        }
        drain_pending();
    }
    return 0;
}

static int lowest_pending(sigset_t set) {
    for (int signo = 1; signo < NSIG; ++signo) {
        if ((set & bit_of(signo)) != 0) return signo;
    }
    return 0;
}

static void wait_tick(void) {
    struct timespec step = {0, 1000000};
    thrd_sleep(&step, NULL);
}

/* Fires SIGALRM once the wall-clock deadline passes. Called from signal wait
 * points because Orbita has no asynchronous interrupt delivery. */
void orb_signal_check_alarm(void) {
    if (alarm_deadline_ms == 0) return;
    if (orb_std_millis() < alarm_deadline_ms) return;
    alarm_deadline_ms = 0;
    queue_signal(SIGALRM);
}

/* Deliver one pending signal that is not blocked. Used by pthread wait points
 * so signals sent with pthread_kill reach a running target thread. */
void orb_signal_poll(void) {
    orb_signal_check_alarm();
    const int signo = lowest_pending(pending_mask & ~blocked_mask);
    if (signo == 0) return;
    pending_mask &= ~bit_of(signo);
    deliver(signo);
}

int sigsuspend(const sigset_t *mask) {
    if (mask == NULL) {
        errno = EINVAL;
        return -1;
    }
    const sigset_t saved = blocked_mask;
    blocked_mask = *mask & ~bit_of(SIGKILL) & ~bit_of(SIGSTOP);
    const unsigned serial = delivery_count;
    for (;;) {
        orb_signal_check_alarm();
        if (delivery_count != serial) break;
        const int signo = lowest_pending(pending_mask & ~blocked_mask);
        if (signo != 0) {
            pending_mask &= ~bit_of(signo);
            deliver(signo);
            break;
        }
        wait_tick();
    }
    blocked_mask = saved;
    errno = EINTR;
    return -1;
}

int sigwait(const sigset_t *set, int *signo) {
    if (set == NULL || signo == NULL) {
        errno = EINVAL;
        return -1;
    }
    for (;;) {
        orb_signal_check_alarm();
        const int selected = lowest_pending(pending_mask & *set);
        if (selected != 0) {
            pending_mask &= ~bit_of(selected);
            *signo = selected;
            return 0;
        }
        wait_tick();
    }
}

int sigwaitinfo(const sigset_t *set, siginfo_t *info) {
    if (set == NULL) {
        errno = EINVAL;
        return -1;
    }
    int signo = 0;
    if (sigwait(set, &signo) != 0) return -1;
    if (info != NULL) {
        info->si_signo = signo;
        info->si_errno = 0;
        info->si_code = SI_USER;
        info->si_pid = 0;
        info->si_uid = 0;
    }
    return signo;
}

int pthread_kill(pthread_t thread, int signo) {
    if (thread == 0) {
        errno = ESRCH;
        return -1;
    }
    if (signo == 0) return 0;
    if (!catchable(signo)) {
        errno = EINVAL;
        return -1;
    }
    if (thrd_current != NULL && thread == (pthread_t)thrd_current()) {
        return queue_signal(signo);
    }
    pending_mask |= bit_of(signo);
    return 0;
}

unsigned int alarm(unsigned int seconds) {
    const uint64_t now = orb_std_millis();
    unsigned int remaining = 0;
    if (alarm_deadline_ms > now) {
        remaining = (unsigned int)((alarm_deadline_ms - now + 999) / 1000);
    }
    alarm_deadline_ms = seconds == 0 ? 0 : now + (uint64_t)seconds * 1000;
    return remaining;
}

void (*signal(int signo, void (*handler)(int)))(int) {
    if (handler == SIG_ERR) return SIG_ERR;
    struct sigaction action;
    action.sa_handler = handler;
    action.sa_mask = 0;
    action.sa_flags = SA_RESTART;
    struct sigaction previous;
    if (sigaction(signo, &action, &previous) != 0) return SIG_ERR;
    return previous.sa_handler;
}

int raise(int signo) {
    if (signo <= 0) {
        errno = EINVAL;
        return -1;
    }
    return kill(getpid(), signo);
}

int kill(pid_t pid, int signo) {
    if (pid != 0 && pid != getpid()) {
        errno = ESRCH;
        return -1;
    }
    if (signo == 0) return 0;
    if (!catchable(signo)) {
        errno = EINVAL;
        return -1;
    }
    return queue_signal(signo);
}
