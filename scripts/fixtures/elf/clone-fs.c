/* Offline x86-64 Orbita guest. A real clone trampoline puts each child
 * on a separate stack. Only the vfork child receives a private TLS base.
 * Neither branch needs a privileged operation or changes the root. */
#define _GNU_SOURCE
#include <asm/prctl.h>
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static _Alignas(16) unsigned char stack[65536];
static _Alignas(16) unsigned char tls[65536];
static volatile int marker;

struct context {
    int shared;
    int home;
    uintptr_t base;
};

static int child(void *data) {
    const struct context *ctx = data;
    uintptr_t observed = 0;
    if (syscall(SYS_arch_prctl, ARCH_GET_FS, &observed) || observed != ctx->base) return 31;
    if (ctx->shared) {
        if (syscall(SYS_fchdir, ctx->home)) return 32;
        if (syscall(SYS_umask, 0077) != 0027) return 33;
    } else {
        if (syscall(SYS_chdir, "/tmp")) return 34;
        if (syscall(SYS_umask, 0027) != 0022) return 35;
    }
    if (syscall(SYS_close, ctx->home)) return 36;
    marker = ctx->shared ? 73 : 17;
    return 0;
}

static int check_file(mode_t expected) {
    const char *name = "orb-fs-permissions";
    int fd = open(name, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0666);
    if (fd < 0) return 0;
    struct stat st;
    int valid = !fstat(fd, &st) && (st.st_mode & 0777) == expected;
    return !close(fd) && !unlink(name) && valid;
}

int main(void) {
    static const char proof[] =
        "CLONE_FS cwd and umask, vfork TLS restored, private fds, modes 0640 0600\n";
    uintptr_t parent_base = 0;
    if (syscall(SYS_arch_prctl, ARCH_GET_FS, &parent_base)) return 10;
    void *child_base = tls + sizeof(tls) / 2;
    if (parent_base == (uintptr_t)child_base) return 11;
    int home = open("/home", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (home < 0 || fchdir(home)) return 12;
    umask(0022);
    for (int shared = 0; shared <= 1; ++shared) {
        int flags = CLONE_FS | SIGCHLD;
        if (shared) flags |= CLONE_VM | CLONE_VFORK | CLONE_SETTLS;
        struct context ctx = { shared, home, shared ? (uintptr_t)child_base : parent_base };
        marker = 0;
        pid_t pid = clone(child, stack + sizeof(stack), flags, &ctx, NULL, child_base, NULL);
        if (pid <= 0) return 13 + shared;
        /* The shared parent cannot return before exit. */
        if (shared && marker != 73) return 15;
        int status;
        if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status)) return 16;
        if (WEXITSTATUS(status)) return WEXITSTATUS(status);
        if (!shared && marker != 0) return 17;
        uintptr_t after = 0;
        if (syscall(SYS_arch_prctl, ARCH_GET_FS, &after) || after != parent_base) return 18;
        if (fcntl(home, F_GETFD) != FD_CLOEXEC) return 19;
        char path[64];
        if (syscall(SYS_getcwd, path, sizeof(path)) < 0 ||
            strcmp(path, shared ? "/home" : "/tmp")) return 20 + shared;
        if (!check_file(shared ? 0600 : 0640)) return 22 + shared;
    }
    if (waitpid(-1, NULL, WNOHANG) != -1 || errno != ECHILD) return 24;
    if (close(home)) return 25;
    return write(STDOUT_FILENO, proof, sizeof(proof) - 1) == (ssize_t)sizeof(proof) - 1 ? 0 : 26;
}
