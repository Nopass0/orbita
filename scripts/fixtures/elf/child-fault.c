/* Guest-only test on a private anonymous page owned by this process.
 * The first child must die on a write after it revokes its own write
 * permission. No signal is raised by hand and no handler is installed. */
#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

int main(void) {
    static const char message[] =
        "wait4 SIGSEGV, exit 139 distinct, parent memory and queue intact\n";
    unsigned char *page = mmap(NULL, 4096, PROT_READ | PROT_WRITE,
                               MAP_ANONYMOUS | MAP_PRIVATE, -1, 0);
    if (page == MAP_FAILED) return 10;
    volatile unsigned char *cell = page;
    *cell = 17;
    const pid_t parent = getpid();
    pid_t first = fork();
    if (first < 0) return 11;
    if (first == 0) {
        if (*cell != 17 || getppid() != parent) _exit(21);
        if (mprotect(page, 4096, PROT_READ)) _exit(22);
        *cell = 29;
        _exit(23);
    }
    int status = 0;
    if (syscall(SYS_wait4, first, &status, 0, NULL) != first ||
        !WIFSIGNALED(status) || WTERMSIG(status) != SIGSEGV) return 12;
    if (getpid() != parent || *cell != 17) return 13;
    *cell = 73;
    pid_t second = fork();
    if (second < 0 || second == first) return 14;
    if (second == 0) _exit(*cell == 73 && getppid() == parent ? 139 : 24);
    status = 0;
    if (syscall(SYS_wait4, second, &status, 0, NULL) != second ||
        !WIFEXITED(status) || WEXITSTATUS(status) != 139) return 15;
    if (syscall(SYS_wait4, -1L, &status, WNOHANG, NULL) != -1 || errno != ECHILD) return 16;
    if (getpid() != parent || *cell != 73 || munmap(page, 4096)) return 17;
    return write(STDOUT_FILENO, message, sizeof(message) - 1) == (ssize_t)sizeof(message) - 1 ? 0 : 18;
}
