#ifndef ORBITA_FREESTANDING_SIGNAL_H
#define ORBITA_FREESTANDING_SIGNAL_H

#include <stdint.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Integer that can be read or written atomically with respect to signal
 * handlers. Delivery is synchronous on the caller's thread, so plain int
 * storage suffices. */
typedef int sig_atomic_t;

/* Conventional x86-64 Linux numbers. Orbita is not POSIX and does not
 * promise a binary-compatible signal ABI; these values are the SDK's own. */
#define SIGHUP 1
#define SIGINT 2
#define SIGQUIT 3
#define SIGILL 4
#define SIGTRAP 5
#define SIGABRT 6
#define SIGBUS 7
#define SIGFPE 8
#define SIGKILL 9
#define SIGUSR1 10
#define SIGSEGV 11
#define SIGUSR2 12
#define SIGPIPE 13
#define SIGALRM 14
#define SIGTERM 15
#define SIGCHLD 17
#define SIGSTOP 19
#define SIGWINCH 28
#define NSIG 32

#define SIG_DFL ((void (*)(int))0)
#define SIG_IGN ((void (*)(int))1)
#define SIG_ERR ((void (*)(int))-1)

typedef unsigned long sigset_t;

#define SIG_BLOCK 0
#define SIG_UNBLOCK 1
#define SIG_SETMASK 2

#define SA_NOCLDSTOP 0x0001
#define SA_NOCLDWAIT 0x0002
#define SA_RESTART 0x10000000
#define SA_NODEFER 0x40000000
#define SA_RESETHAND 0x80000000
#define SA_SIGINFO 0x00000004

struct sigaction {
    void (*sa_handler)(int);
    sigset_t sa_mask;
    int sa_flags;
};

int sigemptyset(sigset_t *set);
int sigfillset(sigset_t *set);
int sigaddset(sigset_t *set, int signo);
int sigdelset(sigset_t *set, int signo);
int sigismember(const sigset_t *set, int signo);
int sigpending(sigset_t *set);

/* Install or query an action. SIGKILL and SIGSTOP cannot be caught, and
 * unsupported numbers fail with EINVAL. sa_mask is blocked while the handler
 * runs, the signal itself is blocked too unless SA_NODEFER is set, and
 * SA_RESETHAND restores SIG_DFL before the handler. SA_RESTART and
 * SA_NOCLD* are accepted and have no effect. */
int sigaction(int signo, const struct sigaction *action,
              struct sigaction *old_action);

/* SIG_BLOCK/SIG_UNBLOCK/SIG_SETMASK. SIGKILL/SIGSTOP bits are ignored.
 * Signals raised while blocked become pending and are delivered when the
 * mask allows them. */
int sigprocmask(int how, const sigset_t *set, sigset_t *old_set);

/* Install handler for signo and return the previous handler. Returns SIG_ERR
 * for an unsupported or uncatchable signal. Delivery stays synchronous in
 * raise/kill; handlers stay installed until replaced. */
void (*signal(int signo, void (*handler)(int)))(int);

/* Deliver signo synchronously to the calling process. A blocked signal is
 * recorded as pending. A handler runs with signo blocked; SIG_IGN does
 * nothing; the default action terminates through abort() (134), except for
 * SIGCHLD which is ignored by default. Returns zero on success or nonzero
 * for an unsupported signal. */
int raise(int signo);

/* kill is limited to pid 0 and the calling process; other identifiers fail
 * with ESRCH. sig 0 performs only the existence check. Unsupported signals
 * fail with EINVAL. */
int kill(pid_t pid, int signo);

#ifdef __cplusplus
}
#endif

#endif
