#ifndef ORBITA_FREESTANDING_SIGNAL_H
#define ORBITA_FREESTANDING_SIGNAL_H

#include <stdint.h>
#include <pthread.h>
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
#define SIGCONT 18
#define SIGSTOP 19
#define SIGWINCH 28
#define NSIG 32

#define SIG_DFL ((void (*)(int))0)
#define SIG_IGN ((void (*)(int))1)
#define SIG_ERR ((void (*)(int))-1)

typedef unsigned long sigset_t;

/* Minimal s_siginfo payload: signo, code and sender identity. */
typedef struct {
    int si_signo;
    int si_errno;
    int si_code;
    int si_pid;
    unsigned int si_uid;
} siginfo_t;

#define SI_USER 0
#define SI_KERNEL 0x80
#define SI_QUEUE (-1)
#define SI_TIMER (-2)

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

/* Atomically install `mask`, wait for one deliverable signal, run its action
 * and return -1 with EINTR. The previous mask is restored on return. */
int sigsuspend(const sigset_t *mask);

/* Wait for a signal in `set` without invoking its handler, remove it from the
 * pending set and store its number. Return 0 or -1 with EINVAL. */
int sigwait(const sigset_t *set, int *signo);
int sigwaitinfo(const sigset_t *set, siginfo_t *info);

/* Send a signal to another thread of this process. Thread identity is the
 * SDK pthread handle; the signal becomes pending until the target reaches a
 * signal wait point (sigwait/sigsuspend/pthread_testcancel/cond wait). */
int pthread_kill(pthread_t thread, int signo);

/* Alarm timer in whole seconds; 0 disarms. SIGALRM is raised when a signal
 * wait point observes the deadline. Returns the seconds left from a previous
 * alarm. */
unsigned int alarm(unsigned int seconds);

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
 * nothing; the default action terminates the process, except for
 * SIGCHLD, SIGWINCH and SIGCONT. SIGSTOP and SIGKILL always use the kernel.
 * Returns zero on success or nonzero for an unsupported signal. */
int raise(int signo);

/* Positive PID, zero for own group, -1 for peers, or a negative group ID.
 * Signal zero checks existence and permissions without sending a signal. */
int kill(pid_t pid, int signo);
int killpg(pid_t group, int signo);

#ifdef __cplusplus
}
#endif

#endif
