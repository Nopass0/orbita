/* Synchronous POSIX signal handling for the single-address-space SDK.
 *
 * There are no asynchronous interrupts: raise()/kill() run the action in the
 * caller's context. Blocked signals are kept pending and drained when the
 * mask changes. Default actions terminate through abort() except SIGCHLD. */
#include "signal.h"

#include "errno.h"
#include "stdlib.h"
#include "unistd.h"

static void (*handlers[NSIG])(int);
static sigset_t handler_masks[NSIG];
static int handler_flags[NSIG];
static sigset_t blocked_mask;
static sigset_t pending_mask;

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
