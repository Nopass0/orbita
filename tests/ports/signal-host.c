/* Host check of the synchronous POSIX signal facade. */
#include <assert.h>
#include <errno.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <threads.h>
#include <unistd.h>

static int handler_calls;
static int handler_last_signo;
static int abort_calls;
static uint64_t fake_millis = 1000;

uint64_t orb_std_millis(void) { return fake_millis++; }

int orb_test_thrd_sleep(const struct timespec *duration, struct timespec *remaining) {
    (void)duration;
    (void)remaining;
    return 0;
}

pid_t orb_test_getpid(void) { return 4242; }
void orb_signal_reset_interrupt(void);
int orb_signal_take_interrupt(void);

_Noreturn void orb_test_abort(void) {
    ++abort_calls;
    _Exit(134);
}

static void counting_handler(int signo) {
    ++handler_calls;
    handler_last_signo = signo;
}

static void reentrant_handler(int signo) {
    ++handler_calls;
    if (handler_calls == 1) raise(signo);
}

static void signal_sets(void) {
    sigset_t set;
    assert(sigemptyset(&set) == 0 && set == 0);
    assert(sigfillset(&set) == 0 && sigismember(&set, SIGUSR1) == 1);
    assert(sigemptyset(&set) == 0);
    assert(sigaddset(&set, SIGUSR1) == 0);
    assert(sigaddset(&set, SIGUSR2) == 0);
    assert(sigismember(&set, SIGUSR1) == 1);
    assert(sigismember(&set, SIGUSR2) == 1);
    assert(sigismember(&set, SIGTERM) == 0);
    assert(sigdelset(&set, SIGUSR1) == 0);
    assert(sigismember(&set, SIGUSR1) == 0);
    errno = 0;
    assert(sigaddset(&set, 0) == -1 && errno == EINVAL);
    errno = 0;
    assert(sigaddset(&set, NSIG) == -1 && errno == EINVAL);
    assert(sigemptyset(NULL) == -1);
}

static void install_and_raise(void) {
    struct sigaction action;
    struct sigaction previous;
    action.sa_handler = counting_handler;
    action.sa_mask = 0;
    action.sa_flags = 0;
    assert(sigaction(SIGUSR1, &action, &previous) == 0);
    assert(previous.sa_handler == SIG_DFL);
    assert(sigaction(SIGUSR1, NULL, &previous) == 0);
    assert(previous.sa_handler == counting_handler);
    handler_calls = 0;
    handler_last_signo = 0;
    assert(raise(SIGUSR1) == 0);
    assert(handler_calls == 1 && handler_last_signo == SIGUSR1);
    assert(kill(getpid(), SIGUSR1) == 0);
    assert(handler_calls == 2);
    assert(raise(SIGWINCH) == 0);
    assert(handler_calls == 2);

    struct sigaction ignore;
    ignore.sa_handler = SIG_IGN;
    ignore.sa_mask = 0;
    ignore.sa_flags = 0;
    assert(sigaction(SIGUSR1, &ignore, NULL) == 0);
    assert(raise(SIGUSR1) == 0 && handler_calls == 2);

    struct sigaction restore;
    restore.sa_handler = SIG_DFL;
    restore.sa_mask = 0;
    restore.sa_flags = 0;
    assert(sigaction(SIGUSR1, &restore, NULL) == 0);
    assert(raise(SIGCHLD) == 0 && abort_calls == 0);
    assert(kill(getpid(), 0) == 0);
    errno = 0;
    assert(kill(9999, SIGUSR1) == -1 && errno == ESRCH);
}

static void masking(void) {
    struct sigaction action;
    action.sa_handler = counting_handler;
    action.sa_mask = 0;
    action.sa_flags = 0;
    assert(sigaction(SIGUSR2, &action, NULL) == 0);
    handler_calls = 0;
    sigset_t set;
    sigset_t old;
    sigemptyset(&set);
    sigaddset(&set, SIGUSR2);
    assert(sigprocmask(SIG_BLOCK, &set, &old) == 0);
    assert((old & (1UL << (SIGUSR2 - 1))) == 0);
    assert(raise(SIGUSR2) == 0);
    assert(handler_calls == 0);
    sigset_t pending;
    assert(sigpending(&pending) == 0);
    assert(sigismember(&pending, SIGUSR2) == 1);
    assert(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0);
    assert(handler_calls == 1);
    assert(sigpending(&pending) == 0);
    assert(sigismember(&pending, SIGUSR2) == 0);

    sigemptyset(&set);
    sigaddset(&set, SIGKILL);
    assert(sigprocmask(SIG_BLOCK, &set, NULL) == 0);
    assert(raise(SIGKILL) == -1);
    errno = 0;
    assert(sigprocmask(99, NULL, NULL) == -1 && errno == EINVAL);

    struct sigaction kill_action;
    kill_action.sa_handler = counting_handler;
    kill_action.sa_mask = 0;
    kill_action.sa_flags = 0;
    errno = 0;
    assert(sigaction(SIGKILL, &kill_action, NULL) == -1 && errno == EINVAL);
    assert(signal(SIGSTOP, counting_handler) == SIG_ERR);
}

static void asynchronous_apis(void) {
    struct sigaction action;
    action.sa_handler = counting_handler;
    action.sa_mask = 0;
    action.sa_flags = 0;
    assert(sigaction(SIGUSR1, &action, NULL) == 0);
    assert(sigaction(SIGALRM, &action, NULL) == 0);

    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGUSR1);
    assert(sigprocmask(SIG_BLOCK, &set, NULL) == 0);
    handler_calls = 0;
    assert(raise(SIGUSR1) == 0 && handler_calls == 0);
    sigset_t empty;
    sigemptyset(&empty);
    errno = 0;
    assert(sigsuspend(&empty) == -1 && errno == EINTR);
    assert(handler_calls == 1 && handler_last_signo == SIGUSR1);
    assert(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0);

    handler_calls = 0;
    assert(raise(SIGUSR1) == 0);
    assert(sigprocmask(SIG_BLOCK, &set, NULL) == 0);
    assert(raise(SIGUSR1) == 0 && handler_calls == 1);
    int received = 0;
    assert(sigwait(&set, &received) == 0 && received == SIGUSR1);
    assert(handler_calls == 1);
    siginfo_t info;
    memset(&info, 0, sizeof info);
    assert(pthread_kill((pthread_t)1234, SIGUSR1) == 0);
    assert(sigwaitinfo(&set, &info) == SIGUSR1);
    assert(info.si_signo == SIGUSR1 && info.si_code == SI_USER);
    errno = 0;
    assert(pthread_kill(0, SIGUSR1) == -1 && errno == ESRCH);
    errno = 0;
    assert(pthread_kill((pthread_t)1234, 12345) == -1 && errno == EINVAL);
    assert(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0);

    handler_calls = 0;
    assert(alarm(1) == 0);
    sigemptyset(&empty);
    errno = 0;
    assert(sigsuspend(&empty) == -1 && errno == EINTR);
    assert(handler_calls == 1 && handler_last_signo == SIGALRM);
    assert(alarm(0) == 0);

    /* Delivery records whether a blocking call must restart or fail EINTR. */
    struct sigaction restart_action;
    restart_action.sa_handler = counting_handler;
    restart_action.sa_mask = 0;
    restart_action.sa_flags = SA_RESTART;
    assert(sigaction(SIGUSR2, &restart_action, NULL) == 0);
    orb_signal_reset_interrupt();
    assert(raise(SIGUSR2) == 0);
    assert(orb_signal_take_interrupt() == 2);
    assert(orb_signal_take_interrupt() == 0);
    restart_action.sa_flags = 0;
    assert(sigaction(SIGUSR2, &restart_action, NULL) == 0);
    assert(raise(SIGUSR2) == 0);
    assert(orb_signal_take_interrupt() == 1);
    assert(sigaction(SIGUSR2, &action, NULL) == 0);
    assert(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0);
}

static void auto_blocking(void) {
    struct sigaction action;
    action.sa_handler = reentrant_handler;
    action.sa_mask = 0;
    action.sa_flags = 0;
    assert(sigaction(SIGALRM, &action, NULL) == 0);
    handler_calls = 0;
    assert(raise(SIGALRM) == 0);
    assert(handler_calls == 2);

    action.sa_handler = counting_handler;
    action.sa_flags = SA_RESETHAND;
    assert(sigaction(SIGPIPE, &action, NULL) == 0);
    handler_calls = 0;
    assert(raise(SIGPIPE) == 0 && handler_calls == 1);
    struct sigaction current;
    assert(sigaction(SIGPIPE, NULL, &current) == 0);
    assert(current.sa_handler == SIG_DFL);
}

int main(void) {
    signal_sets();
    install_and_raise();
    masking();
    asynchronous_apis();
    auto_blocking();
    assert(abort_calls == 0);
    return 0;
}
