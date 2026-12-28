/* Guest-only x86-64 regression for the native seccomp path. The policy
 * applies exclusively to this offline fixture and its own child process.
 * Build and import this ordinary PIE as orb-policy. No external services. */
#define _GNU_SOURCE
#include <errno.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

#define LEN(a) ((unsigned short)(sizeof(a) / sizeof(*(a))))
#define OFF(member) ((unsigned)offsetof(struct seccomp_data, member))
#define LOAD(member) BPF_STMT(BPF_LD | BPF_W | BPF_ABS, OFF(member))
#define IF_EQ(k, yes, no) BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, k, yes, no)
#define RETURN(action) BPF_STMT(BPF_RET | BPF_K, action)

static volatile sig_atomic_t received;

static void on_trap(int sig, siginfo_t *info, void *context) {
    ucontext_t *uc = context;
    if (sig != SIGSYS || info->si_signo != SIGSYS || info->si_code != 1 ||
        info->si_errno != 0x72 || info->si_arch != AUDIT_ARCH_X86_64 ||
        info->si_syscall != SYS_getuid ||
        (uintptr_t)info->si_call_addr != (uintptr_t)uc->uc_mcontext.gregs[REG_RIP] ||
        uc->uc_mcontext.gregs[REG_RAX] != SYS_getuid) return;
    received = 1;
    uc->uc_mcontext.gregs[REG_RAX] = -EACCES;
}

static int signal_policy(void) {
    struct sigaction action = { .sa_sigaction = on_trap, .sa_flags = SA_SIGINFO };
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGSYS, &action, NULL)) return 21;
    struct sock_filter code[] = {
        LOAD(nr), IF_EQ(SYS_getuid, 0, 1), RETURN(SECCOMP_RET_TRAP | 0x72),
        RETURN(SECCOMP_RET_ALLOW),
    };
    struct sock_fprog policy = { LEN(code), code };
    if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0L, &policy)) return 22;
    if (syscall(SYS_getuid) != -1 || errno != EACCES || received != 1) return 23;
    return 0;
}

static int child_policy(void) {
    struct sock_filter code[] = {
        LOAD(nr), IF_EQ(SYS_getppid, 0, 1), RETURN(SECCOMP_RET_KILL_PROCESS),
        RETURN(SECCOMP_RET_ALLOW),
    };
    struct sock_fprog policy = { LEN(code), code };
    if (syscall(SYS_prctl, PR_GET_SECCOMP, 0L, 0L, 0L, 0L) != 2) return 41;
    if (syscall(SYS_getpid) != -1 || errno != EPERM) return 42;
    if (syscall(SYS_prctl, PR_SET_SECCOMP, 2L, &policy, 0L, 0L)) return 43;
    (void)syscall(SYS_getppid);
    return 44; /* unreachable on a correct SIGSYS termination */
}

int main(void) {
    static const char message[] =
        "seccomp 4096 denials, clock unchanged, fork SIGSYS, parent intact, TRAP ucontext\n";
    if (syscall(SYS_prctl, PR_GET_SECCOMP, 0L, 0L, 0L, 0L)) return 1;
    long pid = syscall(SYS_getpid);
    long parent = syscall(SYS_getppid);
    if (pid <= 0 || parent < 0) return 2;
    if (syscall(SYS_prctl, PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L)) return 3;
    uint32_t query = SECCOMP_RET_KILL_PROCESS;
    if (syscall(SYS_seccomp, SECCOMP_GET_ACTION_AVAIL, 0L, &query)) return 4;
    if (syscall(SYS_prctl, PR_SET_SECCOMP, 2L, 0L, 0L, 0L) != -1 || errno != EFAULT)
        return 5;
    if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_TSYNC,
                0L) != -1 || errno != EFAULT) return 6;
    struct sock_filter invalid[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, sizeof(struct seccomp_data)),
        RETURN(SECCOMP_RET_ALLOW),
    };
    struct sock_fprog bad = { LEN(invalid), invalid };
    if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0L, &bad) != -1 || errno != EINVAL)
        return 7;
    if (syscall(SYS_prctl, PR_GET_SECCOMP, 0L, 0L, 0L, 0L) || syscall(SYS_getpid) != pid)
        return 8;

    struct sock_filter code[] = {
        LOAD(arch), IF_EQ(AUDIT_ARCH_X86_64, 1, 0), RETURN(SECCOMP_RET_KILL_PROCESS),
        LOAD(nr), IF_EQ(SYS_getpid, 0, 1), RETURN(SECCOMP_RET_ERRNO | EPERM),
        IF_EQ(SYS_clock_gettime, 0, 3), LOAD(args[0]),
        IF_EQ(CLOCK_MONOTONIC, 0, 1), RETURN(SECCOMP_RET_ERRNO | EACCES),
        RETURN(SECCOMP_RET_ALLOW),
    };
    struct sock_fprog policy = { LEN(code), code };
    if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_TSYNC,
                &policy)) return 9;
    code[5].k = SECCOMP_RET_ALLOW; /* installed filter must have its own copy */
    if (syscall(SYS_prctl, PR_GET_SECCOMP, 0L, 0L, 0L, 0L) != 2) return 10;
    for (int i = 0; i < 4096; i++) {
        if (syscall(SYS_getpid) != -1 || errno != EPERM) return 11;
    }
    struct timespec ts = { 91, 123456789 };
    if (syscall(SYS_clock_gettime, CLOCK_MONOTONIC, &ts) != -1 || errno != EACCES)
        return 12;
    if (ts.tv_sec != 91 || ts.tv_nsec != 123456789) return 13;
    if (syscall(SYS_clock_gettime, CLOCK_REALTIME, &ts)) return 14;
    if (ts.tv_sec == 91 && ts.tv_nsec == 123456789) return 15;
    pid_t child = fork();
    if (child < 0) return 16;
    if (!child) _exit(child_policy());
    int status;
    if (waitpid(child, &status, 0) != child || !WIFSIGNALED(status) ||
        WTERMSIG(status) != SIGSYS) return 17;
    if (syscall(SYS_getppid) != parent || syscall(SYS_getpid) != -1 || errno != EPERM)
        return 18;
    int trap = signal_policy();
    if (trap) return trap;
    return write(STDOUT_FILENO, message, sizeof(message)-1) == (ssize_t)sizeof(message)-1 ? 0 : 19;
}
