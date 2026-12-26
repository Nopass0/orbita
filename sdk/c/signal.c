/* Local handlers run at SDK checkpoints. Kernel routing and dispositions
 * also cover blocked and CPU-bound targets in the same process family. */
#include "job.h"
#include "orbita.h"
extern int64_t orb_process_control(unsigned, int32_t, uint32_t, uint32_t, uint32_t)
    __attribute__((weak));
extern int64_t orb_process_signal_entry(uintptr_t, uintptr_t) __attribute__((weak));
extern int64_t orb_process_signal_return(void) __attribute__((weak));
extern int64_t orb_process_alarm(uint64_t) __attribute__((weak));
#include "signal.h"

#include "errno.h"
#include "stdlib.h"
#include "unistd.h"

extern uint64_t orb_std_millis(void);
extern thrd_t thrd_current(void) __attribute__((weak));

static uint64_t alarm_deadline_ms;
static int kernel_alarm_armed;
static int interrupt_state; /* 0 none, 1 EINTR, 2 restart after handler */
static int signal_entry_registered;
static unsigned char signal_stack[16384] __attribute__((aligned(16)));

extern void orb_signal_async_trampoline(void);
__asm__(
    ".text\n"
    ".globl orb_signal_async_trampoline\n"
    "orb_signal_async_trampoline:\n"
    "  andq $-16, %rsp\n"
    "  call orb_signal_async_dispatch\n"
    "  ud2\n"
);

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
        case SIGCONT: case SIGWINCH:
            return 1;
        default:
            return 0;
    }
}

static int default_ignored(int signo) {
    return signo == SIGCHLD || signo == SIGWINCH || signo == SIGCONT;
}

static sigset_t bit_of(int signo) {
    return (sigset_t)1 << (signo - 1);
}

static void publish_policy(void) {
    if (!orb_process_control) return;
    uint32_t caught = 0, ignored = 0;
    for (int n = 1; n < NSIG; ++n) {
        if (handlers[n] == SIG_IGN) ignored |= bit_of(n);
        else if (handlers[n] != SIG_DFL) caught |= bit_of(n);
    }
    orb_process_control(JOB_POLICY, (int32_t)blocked_mask, caught, ignored,
                        handler_flags[SIGCHLD] & SA_NOCLDSTOP);
}

static void collect_signals(void) {
    if (!orb_process_control) return;
    const int64_t bits = orb_process_control(JOB_PENDING, 0, 0, 0, 0);
    if (bits > 0) pending_mask |= (sigset_t)bits;
}

void orb_signal_start(void) {
    if (!orb_process_control) return;
    const int64_t blocked = orb_process_control(JOB_MASK, 0, 0, 0, 0);
    const int64_t ignored = orb_process_control(JOB_MASK, 1, 0, 0, 0);
    if (blocked >= 0) blocked_mask = (sigset_t)blocked;
    if (ignored > 0) {
        for (int n = 1; n < NSIG; ++n)
            if ((sigset_t)ignored & bit_of(n)) handlers[n] = SIG_IGN;
    }
    if (orb_process_signal_entry && !signal_entry_registered) {
        if (orb_process_signal_entry((uintptr_t)orb_signal_async_trampoline,
                                     (uintptr_t)(signal_stack + sizeof signal_stack)) >= 0)
            signal_entry_registered = 1;
    }
}

void orb_signal_after_fork(void) {
    alarm_deadline_ms = 0;
    kernel_alarm_armed = 0;
    pending_mask = 0;
    delivery_count = 0;
    interrupt_state = 0;
}

static void drain_pending(void);

static void deliver(int signo) {
    void (*handler)(int) = handlers[signo];
    if (handler == SIG_IGN) return;
    if (handler == SIG_DFL || handler == NULL) {
        if (default_ignored(signo)) return;
        if (orb_process_control) orb_process_control(JOB_SIGNAL_EXIT, signo, 0, 0, 0);
        abort();
    }
    const sigset_t saved = blocked_mask;
    if ((handler_flags[signo] & SA_NODEFER) == 0) {
        blocked_mask |= bit_of(signo);
    }
    blocked_mask |= handler_masks[signo] & ~bit_of(SIGKILL) & ~bit_of(SIGSTOP);
    if ((handler_flags[signo] & SA_RESETHAND) != 0) {
        handlers[signo] = SIG_DFL;
        handler_masks[signo] = 0;
        handler_flags[signo] = 0;
    }
    publish_policy();
    ++delivery_count;
    const int restart = (handler_flags[signo] & SA_RESTART) != 0;
    if (restart) {
        if (interrupt_state == 0) interrupt_state = 2;
    } else {
        interrupt_state = 1;
    }
    handler(signo);
    blocked_mask = saved;
    publish_policy();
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
    if (handlers[signo] == SIG_IGN) return 0;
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
    collect_signals();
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
        if (handlers[signo] == SIG_IGN) pending_mask &= ~bit_of(signo);
        publish_policy();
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
        publish_policy();
        collect_signals();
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
    collect_signals();
    if (kernel_alarm_armed) return;
    if (alarm_deadline_ms == 0) return;
    if (orb_std_millis() < alarm_deadline_ms) return;
    alarm_deadline_ms = 0;
    queue_signal(SIGALRM);
}

void orb_signal_reset_interrupt(void) {
    interrupt_state = 0;
}

int orb_signal_take_interrupt(void) {
    const int state = interrupt_state;
    interrupt_state = 0;
    return state;
}

void orb_signal_async_dispatch(void) {
    orb_signal_poll();
    if (orb_process_signal_return) (void)orb_process_signal_return();
    for (;;) __asm__ volatile("pause");
}

/* Deliver pending signals that are not blocked. Used by pthread wait points
 * so signals sent with pthread_kill reach a running target thread. */
void orb_signal_poll(void) {
    orb_signal_check_alarm();
    drain_pending();
}

int sigsuspend(const sigset_t *mask) {
    if (mask == NULL) {
        errno = EINVAL;
        return -1;
    }
    const sigset_t saved = blocked_mask;
    blocked_mask = *mask & ~bit_of(SIGKILL) & ~bit_of(SIGSTOP);
    publish_policy();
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
    publish_policy();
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
    if (orb_process_alarm && orb_process_alarm(alarm_deadline_ms) >= 0)
        kernel_alarm_armed = 1;
    else
        kernel_alarm_armed = 0;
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
    if (signo && !catchable(signo) && signo != SIGKILL && signo != SIGSTOP) {
        errno = EINVAL;
        return -1;
    }
    if (pid == getpid() && signo != SIGKILL && signo != SIGSTOP)
        return signo ? queue_signal(signo) : 0;
    if (!orb_process_control) {
        errno = (signo == SIGKILL || signo == SIGSTOP) ? EINVAL : ESRCH;
        return -1;
    }
    const int64_t result = orb_process_control(JOB_KILL, pid, (uint32_t)signo, 0, 0);
    if (result == -ORB_FS_UNSUPPORTED && pid == 0 && signo != SIGKILL && signo != SIGSTOP)
        return signo ? queue_signal(signo) : 0;
    if (result < 0) {
        errno = result == -ORB_FS_BUSY ? EAGAIN :
                result == -ORB_FS_PERMISSION_DENIED ? EPERM :
                result == -ORB_FS_INVALID_ARGUMENT ? EINVAL : ESRCH;
        return -1;
    }
    if (signo) orb_signal_poll();
    return 0;
}

int killpg(pid_t group, int signo) {
    if (group < 0 || group == 1) { errno = EINVAL; return -1; }
    return kill(-group, signo);
}

void orb_signal_broken_pipe(void) { queue_signal(SIGPIPE); }
