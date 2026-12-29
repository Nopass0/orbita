/* User process probe for Linux x86-64 thread-directed delivery on Orbita. */
#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

static int post(int signal, int value) {
    siginfo_t input = {0};
    input.si_signo = signal;
    input.si_code = SI_QUEUE;
    input.si_pid = getpid();
    input.si_uid = getuid();
    input.si_value.sival_int = value;
    return syscall(SYS_rt_tgsigqueueinfo, input.si_pid, syscall(SYS_gettid), signal, &input);
}

static volatile sig_atomic_t received;

static void handler(int signal, siginfo_t *info, void *context) {
    (void)context;
    if (signal == SIGUSR2 && info->si_signo == SIGUSR2 && info->si_code == SI_QUEUE
        && info->si_value.sival_int == 51)
        received++;
}

int main(void) {
    sigset_t signals;
    const struct timespec now = {0, 0};
    sigemptyset(&signals);
    sigaddset(&signals, SIGUSR1);
    sigaddset(&signals, 40);
    if (sigprocmask(SIG_BLOCK, &signals, NULL) != 0)
        return 1;
    if (post(40, 17) || post(SIGUSR1, 19) || post(SIGUSR1, 23) || post(40, 29))
        return 2;
    const int expected[] = {19, 17, 29};
    siginfo_t result;
    for (int i = 0; i < 3; i++) {
        int next = i ? 40 : SIGUSR1;
        if (sigtimedwait(&signals, &result, &now) != next || result.si_signo != next
            || result.si_code != SI_QUEUE || result.si_value.sival_int != expected[i]
            || result.si_pid != getpid() || result.si_uid != getuid())
            return 3 + i;
    }
    if (sigtimedwait(&signals, &result, &now) != -1 || errno != EAGAIN)
        return 6;
    struct sigaction action = {.sa_sigaction = handler, .sa_flags = SA_SIGINFO};
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGUSR2, &action, NULL) || post(SIGUSR2, 51) || received != 1)
        return 7;
    static const char message[] = "Queued signals: coalescing, real-time FIFO and handler verified\n";
    return write(STDOUT_FILENO, message, sizeof(message)-1) == (ssize_t)sizeof(message)-1 ? 0 : 8;
}
