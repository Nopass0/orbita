/* Preemptive fork + waitpid + interprocess pipe probe (stage 2b).
 *
 * Child 1 inherits the pipe, writes "fork-child" and exits 7. The parent
 * blocks on read (empty pipe) so the scheduler switches to the child, then
 * blocks in waitpid for child 2 (which exits 9 without writing), exercising
 * both blocking paths and two address-space switches. */
#include <stdio.h>
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <string.h>
#include <threads.h>
#include <sys/wait.h>
#include <unistd.h>

extern uint64_t orb_std_millis(void);
extern unsigned char orb_thread_avx;
extern void orb_thread_init(void);

/* Force separate data pages for user and kernel writes. */
static volatile unsigned char pages[3][4096] __attribute__((aligned(4096)));

/* The first store after fork faults on the shared page. Keep both halves of
 * each register live across that fault, a TIME_MS syscall and a timer quantum.
 * The whole interval is one asm block since SysV calls may clobber every YMM. */
static int avx_round(uint64_t token)
{
    uint64_t expected[16], actual[16];
    for (unsigned i = 0; i < 16; ++i) expected[i] = (token << 32) | (i + 1u);
    const uint64_t request[6] = {8};
    int64_t now = 8;
    __asm__ volatile (
        "vmovdqu   0(%[src]), %%ymm0\n\t"
        "vmovdqu  32(%[src]), %%ymm3\n\t"
        "vmovdqu  64(%[src]), %%ymm6\n\t"
        "vmovdqu  96(%[src]), %%ymm15\n\t"
        "movb %b[tag], (%[cow])\n\t"
        "syscall\n\t"
        "mov $4000000, %%ecx\n"
        "1: sub $1, %%ecx\n\t"
        "jnz 1b\n\t"
        "vmovdqu %%ymm0,    0(%[dst])\n\t"
        "vmovdqu %%ymm3,   32(%[dst])\n\t"
        "vmovdqu %%ymm6,   64(%[dst])\n\t"
        "vmovdqu %%ymm15,  96(%[dst])"
        : "+&a"(now)
        : "D"(request), [src] "r"(expected), [dst] "r"(actual),
          [cow] "r"(&pages[0][17]), [tag] "r"(token)
        : "rcx", "rdx", "r8", "r9", "r10", "r11", "memory", "cc",
          "ymm0", "ymm3", "ymm6", "ymm15");
    return now >= 0 && pages[0][17] == (unsigned char)token &&
           memcmp(expected, actual, sizeof expected) == 0;
}

static int cow_probe(void)
{
    int channel[2], status = 0;
    if (pipe(channel)) return 202;
    pages[0][17] = 31;
    pages[1][0] = 32;
    pages[2][0] = 33;
    const pid_t child = fork();
    if (child < 0) return 203;
    if (!child) {
        if (pages[0][17] != 31 || pages[1][0] != 32) _exit(204);
        pages[0][17] = 41;
        const pid_t grandchild = fork();
        if (grandchild < 0) _exit(205);
        if (!grandchild) {
            if (pages[0][17] != 41 || pages[2][0] != 33) _exit(206);
            pages[0][17] = 51;
            pages[2][0] = 53;
            _exit(12);
        }
        if (waitpid(grandchild, &status, 0) != grandchild ||
            !WIFEXITED(status) || WEXITSTATUS(status) != 12 ||
            pages[0][17] != 41 || pages[2][0] != 33) _exit(207);
        if (write(channel[1], "K", 1) != 1) _exit(208);
        _exit(13);
    }
    pages[0][17] = 61;
    if (read(channel[0], (void *)pages[1], 1) != 1 || pages[1][0] != 'K')
        return 209;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status) ||
        WEXITSTATUS(status) != 13 || pages[0][17] != 61 || pages[2][0] != 33)
        return 210;
    pages[2][0] = 63; /* sole remaining owner */
    close(channel[0]);
    close(channel[1]);
    printf("fork-probe: COW three generations ok\n");
    return 0;
}

static volatile sig_atomic_t children, broken, received;
static void notice(int sig)
{
    if (sig == SIGCHLD) ++children;
    if (sig == SIGPIPE) ++broken;
    if (sig == SIGUSR1) ++received;
}

static int jobs_probe(void)
{
    const pid_t root = getpid();
    if (getpgid(0) != root || getpgrp() != root || getsid(0) != root ||
        setsid() != -1 || errno != EPERM) return 211;
    if (signal(SIGCHLD, notice) == SIG_ERR || signal(SIGUSR1, notice) == SIG_ERR ||
        signal(SIGPIPE, notice) == SIG_ERR) return 212;
    int status = 0, fds[2];
    if (pipe(fds) != 0) return 213;
    const pid_t leader = fork();
    if (leader < 0) return 214;
    if (!leader) {
        close(fds[1]);
        if (getppid() != root || getsid(0) != root) _exit(215);
        char byte;
        if (read(fds[0], &byte, 1) != 1 || getpgrp() != getpid()) _exit(216);
        if (kill(root, SIGUSR1) || setsid() != -1 || errno != EPERM) _exit(217);
        _exit(14);
    }
    close(fds[0]);
    if (setpgid(leader, 0) || getpgid(leader) != leader ||
        kill(leader, 0) || killpg(leader, 0) || write(fds[1], "G", 1) != 1) return 218;
    if (waitpid(-leader, &status, 0) != leader || WEXITSTATUS(status) != 14 ||
        children != 1 || received != 1) return 219;
    if (kill(leader, 0) != -1 || errno != ESRCH) return 220;
    if (write(fds[1], "X", 1) != -1 || errno != EPIPE || broken != 1) return 221;
    sigset_t mask, pending;
    sigemptyset(&mask);
    sigaddset(&mask, SIGPIPE);
    if (sigprocmask(SIG_BLOCK, &mask, NULL) ||
        write(fds[1], "X", 1) != -1 || errno != EPIPE || broken != 1 ||
        sigpending(&pending) || !sigismember(&pending, SIGPIPE) ||
        sigprocmask(SIG_UNBLOCK, &mask, NULL) || broken != 2) return 234;
    if (signal(SIGPIPE, SIG_IGN) == SIG_ERR ||
        write(fds[1], "X", 1) != -1 || errno != EPIPE || broken != 2) return 235;
    close(fds[1]);

    const pid_t session = fork();
    if (session < 0) return 222;
    if (!session) {
        const pid_t me = getpid();
        if (setsid() != me || getpgrp() != me || getsid(0) != me) _exit(223);
        const pid_t orphan = fork();
        if (orphan < 0) _exit(224);
        if (orphan) _exit(15);
        while (getppid() == me) { }
        if (getppid() != root || getpgrp() != me || getsid(0) != me) _exit(225);
        _exit(16);
    }
    if (waitpid(session, &status, 0) != session || WEXITSTATUS(status) != 15) return 226;
    if (waitpid(-session, &status, 0) <= 0 || WEXITSTATUS(status) != 16) return 227;

    const pid_t victim = fork();
    if (victim < 0) return 228;
    if (!victim) for (;;) __asm__ volatile ("pause");
    if (setpgid(victim, 0) || killpg(victim, SIGKILL) ||
        waitpid(victim, &status, 0) != victim || !WIFSIGNALED(status) ||
        WTERMSIG(status) != SIGKILL) return 229;

    const pid_t writer = fork();
    if (writer < 0) return 230;
    if (!writer) {
        signal(SIGPIPE, SIG_DFL);
        if (pipe(fds) || close(fds[0])) _exit(231);
        write(fds[1], "X", 1);
        _exit(232);
    }
    if (waitpid(0, &status, 0) != writer || !WIFSIGNALED(status) ||
        WTERMSIG(status) != SIGPIPE) return 233;
    sigemptyset(&mask);
    sigaddset(&mask, SIGCHLD);
    sigaddset(&mask, SIGUSR1);
    const int old_count = children;
    if (sigprocmask(SIG_BLOCK, &mask, NULL)) return 236;
    const pid_t peer = fork();
    if (peer < 0) return 237;
    if (!peer) {
        if (kill(root, SIGUSR1)) _exit(238);
        if (geteuid() == 0 && (setuid(1001) || kill(root, 0) != -1 ||
            errno != EPERM || kill(root, SIGUSR1) != -1 || errno != EPERM)) _exit(239);
        _exit(17);
    }
    if (waitpid(peer, &status, 0) != peer || WEXITSTATUS(status) != 17 ||
        children != old_count || sigpending(&pending) ||
        !sigismember(&pending, SIGCHLD) || !sigismember(&pending, SIGUSR1))
        return 240;
    if (sigprocmask(SIG_UNBLOCK, &mask, NULL) ||
        children != old_count + 1 || received != 2) return 241;
    printf("fork-probe: groups sessions adoption kill SIGCHLD SIGPIPE ok\n");
    return 0;
}

static volatile sig_atomic_t continued;
static void on_continue(int sig)
{
    if (sig == SIGCONT) ++continued;
}

static int stop_probe(void)
{
    int gate[2], ack[2], status = 0;
    char byte;
    if (pipe(gate) || pipe(ack)) return 151;
    const int initial = children;
    const pid_t child = fork();
    if (child < 0) return 152;
    if (child == 0) {
        close(gate[1]);
        close(ack[0]);
        sigset_t mask, pending;
        sigemptyset(&mask);
        sigaddset(&mask, SIGCONT);
        sigaddset(&mask, SIGSTOP);
        if (setpgid(0, 0) || signal(SIGCONT, on_continue) == SIG_ERR ||
            sigprocmask(SIG_BLOCK, &mask, NULL) || raise(SIGSTOP)) _exit(153);
        /* SIGCONT must resume the process even while its handler is blocked. */
        if (continued || sigpending(&pending) || !sigismember(&pending, SIGCONT) ||
            sigprocmask(SIG_UNBLOCK, &mask, NULL) || continued != 1) _exit(154);
        if (signal(SIGCONT, SIG_IGN) == SIG_ERR || write(ack[1], "A", 1) != 1)
            _exit(155);
        if (read(gate[0], &byte, 1) != 1 || byte != 'G') _exit(156);
        if (write(ack[1], "B", 1) != 1 || read(gate[0], &byte, 1) != 1)
            _exit(157);
        _exit(32);
    }
    close(gate[0]);
    close(ack[1]);
    if (waitpid(child, &status, WUNTRACED) != child ||
        !WIFSTOPPED(status) || WSTOPSIG(status) != SIGSTOP ||
        WIFSIGNALED(status) || WIFEXITED(status) || children != initial + 1)
        return 158;
    if (kill(child, SIGSTOP) || waitpid(child, NULL, WUNTRACED | WNOHANG) ||
        waitpid(child, NULL, WNOHANG) || killpg(child, SIGCONT)) return 159;
    if (waitpid(-child, &status, WCONTINUED) != child ||
        !WIFCONTINUED(status) || WIFSIGNALED(status) || WIFSTOPPED(status) ||
        waitpid(child, NULL, WCONTINUED | WNOHANG) || children != initial + 2)
        return 160;
    if (read(ack[0], &byte, 1) != 1 || byte != 'A') return 161;
    struct sigaction policy = { .sa_handler = notice, .sa_flags = SA_NOCLDSTOP };
    if (sigaction(SIGCHLD, &policy, NULL) || killpg(child, SIGSTOP) ||
        waitpid(child, NULL, WCONTINUED | WNOHANG) ||
        waitpid(-child, &status, WUNTRACED | WNOHANG) != child ||
        !WIFSTOPPED(status) || write(gate[1], "G", 1) != 1) return 162;
    /* Pipe progress and timer ticks must not wake the stopped reader. */
    struct pollfd check = { .fd = ack[0], .events = POLLIN };
    if (poll(&check, 1, 40) != 0 || kill(child, SIGCONT) || kill(child, SIGCONT) ||
        waitpid(child, NULL, WNOHANG) ||
        waitpid(child, &status, WUNTRACED | WCONTINUED) != child ||
        !WIFCONTINUED(status) || waitpid(child, NULL, WNOHANG | WCONTINUED) ||
        children != initial + 2) return 163;
    if (read(ack[0], &byte, 1) != 1 || byte != 'B' ||
        write(gate[1], "X", 1) != 1 || waitpid(child, &status, 0) != child ||
        !WIFEXITED(status) || WEXITSTATUS(status) != 32 || children != initial + 3)
        return 164;
    close(gate[1]);
    close(ack[0]);

    const pid_t victim = fork();
    if (victim < 0) return 165;
    if (!victim) { raise(SIGSTOP); _exit(33); }
    if (waitpid(victim, &status, WUNTRACED) != victim || !WIFSTOPPED(status) ||
        kill(victim, SIGKILL) || waitpid(victim, &status, 0) != victim ||
        !WIFSIGNALED(status) || WTERMSIG(status) != SIGKILL) return 166;
    printf("fork-probe: SIGSTOP SIGCONT WUNTRACED WCONTINUED ok\n");
    return 0;
}

static volatile sig_atomic_t async_signals;
static void on_async_signal(int signo)
{
    (void)signo;
    ++async_signals;
}

static int async_signal_probe(void)
{
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_handler = on_async_signal;
    if (sigaction(SIGALRM, &action, NULL) != 0) return 250;
    int fds[2];
    if (pipe(fds) != 0) return 250;
    async_signals = 0;
    if (alarm(1) != 0) return 251;
    char byte = 0;
    errno = 0;
    if (read(fds[0], &byte, 1) != -1 || errno != EINTR || async_signals != 1)
        return 252;
    (void)alarm(0);

    /* SA_RESTART restarts the pipe read after SIGALRM until the child writes. */
    action.sa_flags = SA_RESTART;
    if (sigaction(SIGALRM, &action, NULL) != 0) return 253;
    async_signals = 0;
    const pid_t writer = fork();
    if (writer < 0) return 253;
    if (!writer) {
        sleep(2);
        if (write(fds[1], "R", 1) != 1) _exit(41);
        _exit(42);
    }
    if (alarm(1) != 0) return 254;
    errno = 0;
    const ssize_t restarted = read(fds[0], &byte, 1);
    int status = 0;
    if (restarted != 1 || byte != 'R' || async_signals != 1) return 255;
    if (waitpid(writer, &status, 0) != writer || !WIFEXITED(status) ||
        WEXITSTATUS(status) != 42) return 255;
    (void)alarm(0);

    /* waitpid is interrupted with EINTR when the handler lacks SA_RESTART. */
    action.sa_flags = 0;
    if (sigaction(SIGALRM, &action, NULL) != 0) return 256;
    async_signals = 0;
    int exit_gate[2];
    if (pipe(exit_gate) != 0) return 256;
    const pid_t slow = fork();
    if (slow < 0) {
        close(exit_gate[0]);
        close(exit_gate[1]);
        return 256;
    }
    if (!slow) {
        close(exit_gate[1]);
        /* The child may exit normally only after the parent sees EINTR.
         * A separate finite guard reports a failed synchronization instead
         * of silently extending the parent's one-second alarm. */
        struct pollfd gate = { .fd = exit_gate[0], .events = POLLIN };
        char release = 0;
        if (poll(&gate, 1, 4000) != 1 ||
            read(exit_gate[0], &release, 1) != 1 || release != 'G')
            _exit(46);
        close(exit_gate[0]);
        _exit(43);
    }
    close(exit_gate[0]);
    if (alarm(1) != 0) { close(exit_gate[1]); return 257; }
    errno = 0;
    const pid_t interrupted = waitpid(slow, &status, 0);
    const int wait_error = errno;
    const sig_atomic_t delivered = async_signals;
    (void)alarm(0);
    if (interrupted != -1 || wait_error != EINTR || delivered != 1) {
        printf("fork-probe: waitpid interrupt result=%d errno=%d signals=%d status=%d\n",
               (int)interrupted, wait_error, (int)delivered, status);
        close(exit_gate[1]);
        return 258;
    }
    if (write(exit_gate[1], "G", 1) != 1) {
        close(exit_gate[1]);
        return 258;
    }
    close(exit_gate[1]);
    if (waitpid(slow, &status, 0) != slow || !WIFEXITED(status) ||
        WEXITSTATUS(status) != 43 || async_signals != 1) return 258;
    printf("fork-probe: waitpid gate released after EINTR, exit=43\n");

    /* Another process's kill interrupts a blocked read with EINTR. */
    action.sa_handler = on_async_signal;
    action.sa_flags = 0;
    if (sigaction(SIGUSR1, &action, NULL) != 0) return 259;
    async_signals = 0;
    const pid_t root = getpid();
    const pid_t killer = fork();
    if (killer < 0) return 259;
    if (!killer) {
        struct timespec pause = {0, 100000000};
        thrd_sleep(&pause, NULL);
        if (kill(root, SIGUSR1) != 0) _exit(44);
        _exit(45);
    }
    errno = 0;
    if (read(fds[0], &byte, 1) != -1 || errno != EINTR || async_signals != 1)
        return 260;
    if (waitpid(killer, &status, 0) != killer || !WIFEXITED(status) ||
        WEXITSTATUS(status) != 45) return 260;

    /* The alarm handler runs asynchronously in a CPU-bound ring-3 loop. */
    action.sa_handler = on_async_signal;
    action.sa_flags = 0;
    if (sigaction(SIGALRM, &action, NULL) != 0) return 261;
    async_signals = 0;
    const uint64_t started = orb_std_millis();
    if (alarm(1) != 0) return 261;
    unsigned long long spins = 0;
    while (async_signals == 0) {
        __asm__ volatile ("pause");
        if ((++spins & 0x3ffffffULL) == 0 &&
            orb_std_millis() - started > 4000) return 262;
    }
    (void)alarm(0);
    close(fds[0]);
    close(fds[1]);
    printf("fork-probe: async SIGALRM EINTR/SA_RESTART waitpid kill cpu-loop ok\n");
    return 0;
}

int orb_app_main(void)
{
    int fds[2];
    if (pipe(fds) != 0) return 190;

    const pid_t first = fork();
    if (first < 0) return 191;
    if (first == 0) {
        const char message[] = "fork-child";
        if (write(fds[1], message, sizeof message - 1) != (ssize_t)(sizeof message - 1))
            _exit(21);
        _exit(7);
    }

    char buffer[32];
    memset(buffer, 0, sizeof buffer);
    const ssize_t count = read(fds[0], buffer, sizeof buffer);
    if (count != 10 || memcmp(buffer, "fork-child", 10) != 0) return 192;

    int status = 0;
    if (waitpid(first, &status, 0) != first) return 193;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 7) return 194;

    const pid_t second = fork();
    if (second < 0) return 195;
    if (second == 0) _exit(9);
    status = 0;
    if (waitpid(second, &status, 0) != second) return 196;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 9) return 197;

    /* Keep ordinary single-threaded C startup free of a CPU feature probe.
     * This test needs the same AVX selection as the C thread switcher. */
    orb_thread_init();
    /* WNOHANG never schedules a child. The two busy loops also exercise
     * distinct XMM/YMM and GPR values across timer-driven round trips. */
    pages[0][17] = 0;
    const pid_t third = fork();
    if (third < 0) return 198;
    const unsigned long token = third ? 0x12345678UL : 0x76543210UL;
    for (int round = 0; round < 32; ++round) {
        if (orb_thread_avx) {
            if (!avx_round(token)) _exit(199);
        } else {
            unsigned long observed;
            __asm__ volatile (
                "movq %1, %%xmm3\n\t"
                "mov $4000000, %%ecx\n"
                "1: sub $1, %%ecx\n\t"
                "jnz 1b\n\t"
                "movq %%xmm3, %0"
                : "=r"(observed) : "r"(token) : "rcx", "xmm3", "cc");
            if (observed != token) _exit(199);
        }
        if (!third) {
            if (round == 3) _exit(11);
            continue;
        }
        const pid_t done = waitpid(third, &status, WNOHANG);
        if (done == 0) continue;
        if (done != third || !WIFEXITED(status) || WEXITSTATUS(status) != 11)
            return 200;
        printf("fork-probe: timer child=%d status=11 round=%d\n", (int)third, round);
        break;
    }
    if (WEXITSTATUS(status) != 11) return 201;
    printf("fork-probe: %s\n", orb_thread_avx ? "AVX_STATE_PASS" : "AVX_STATE_SKIP");

    int cow = cow_probe();
    if (cow) return cow;
    int jobs = jobs_probe();
    if (jobs) return jobs;
    int stopped = stop_probe();
    if (stopped) return stopped;
    int async_status = async_signal_probe();
    if (async_status) return async_status;
    printf("fork-probe: first=%d status=%d second=%d status=%d data=%s\n",
           (int)first, 7, (int)second, 9, buffer);

    /* The launch status remains zero even if this descendant exits last. */
    const pid_t tail = fork();
    if (tail < 0) return 242;
    if (!tail) {
        while (getppid() > 0) { }
        if (getppid() == 0) printf("fork-probe: orphan survived root exit\n");
        _exit(31);
    }
    return 0;
}
