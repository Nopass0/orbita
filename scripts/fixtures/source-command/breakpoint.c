/* Linux x86-64 test command for the ordinary linked source launch. */
#define _GNU_SOURCE
#include <signal.h>
#include <stdint.h>
#include <sys/wait.h>
#include <ucontext.h>
#include <unistd.h>

static volatile sig_atomic_t seen;
static volatile uintptr_t continuation;
static unsigned char alt[32768];

static void on_breakpoint(int sig, siginfo_t *info, void *context) {
    const ucontext_t *uc = context;
    const greg_t *regs = uc->uc_mcontext.gregs;
    uintptr_t local = (uintptr_t)&uc;
    if (sig != SIGTRAP || info->si_signo != SIGTRAP || info->si_code != SI_KERNEL ||
        info->si_errno || info->si_addr || regs[REG_TRAPNO] != 3 || regs[REG_ERR] ||
        (uintptr_t)regs[REG_RIP] != continuation || regs[REG_RAX] != 231 ||
        regs[REG_RCX] != 0x1234 || regs[REG_R11] != 0xabcd || seen ||
        local < (uintptr_t)alt || local >= (uintptr_t)(alt + sizeof alt)) {
        _exit(31);
    }
    seen = 1;
}

static int run(int mode) {
    struct sigaction action = {.sa_sigaction = on_breakpoint, .sa_flags = SA_SIGINFO | SA_ONSTACK};
    stack_t stack = {.ss_sp = alt, .ss_size = sizeof alt};
    sigset_t mask;
    sigemptyset(&action.sa_mask);
    sigemptyset(&mask);
    sigaddset(&mask, SIGTRAP);
    if (mode == 1) action.sa_handler = SIG_DFL;
    if (mode == 2) action.sa_handler = SIG_IGN;
    if (sigaltstack(&stack, NULL) || sigaction(SIGTRAP, &action, NULL) ||
        sigprocmask(mode == 3 ? SIG_BLOCK : SIG_UNBLOCK, &mask, NULL)) return 11;

    unsigned long ax, cx, r11;
    /* SYSCALL would overwrite RCX and R11. #BP must preserve both. */
    __asm__ volatile(
        "lea 1f(%%rip), %%rax\n\t"
        "mov %%rax, %0\n\t"
        "mov $231, %%eax\n\t"
        "mov $0x1234, %%ecx\n\t"
        "mov $0xabcd, %%r11d\n\t"
        "int3\n"
        "1: mov %%r11, %3"
        : "=m"(continuation), "=&a"(ax), "=&c"(cx), "=r"(r11)
        :
        : "memory", "r11");
    return !mode && seen == 1 && ax == 231 && cx == 0x1234 && r11 == 0xabcd ? 0 : 12;
}

int main(void) {
    static const char message[] =
        "SIGTRAP SI_KERNEL on altstack, registers restored, three child signals verified\n";
    for (int mode = 1; mode <= 3; ++mode) {
        pid_t child = fork();
        if (child < 0) return 21;
        if (!child) _exit(run(mode));
        int status;
        if (waitpid(child, &status, 0) != child || !WIFSIGNALED(status) ||
            WTERMSIG(status) != SIGTRAP) return 21 + mode;
    }
    int rc = run(0);
    if (rc) return rc;
    return write(1, message, sizeof message - 1) == sizeof message - 1 ? 0 : 25;
}
