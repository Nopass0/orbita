/* Orbita guest only. Exercise a private user-namespace credential, its
 * one local operation, and rejection of all broader requests. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <linux/sched.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static _Alignas(16) unsigned char stack[65536];
static _Alignas(16) unsigned char tls[65536];
static const unsigned admin = 1u << CAP_SYS_ADMIN;
static const unsigned other = 1u << CAP_SYS_CHROOT;

static int sets(unsigned effective, unsigned permitted) {
    struct __user_cap_header_struct h = { _LINUX_CAPABILITY_VERSION_3, 0 };
    struct __user_cap_data_struct d[2] = {{0}};
    d[0].effective = effective;
    d[0].permitted = permitted;
    return (int)syscall(SYS_capset, &h, d);
}

static int is_set(unsigned effective, unsigned permitted) {
    struct __user_cap_header_struct h = { _LINUX_CAPABILITY_VERSION_3, 0 };
    struct __user_cap_data_struct d[2];
    memset(d, 0xff, sizeof(d));
    return !syscall(SYS_capget, &h, d) &&
           d[0].effective == effective && d[0].permitted == permitted && !d[0].inheritable &&
           !d[1].effective && !d[1].permitted && !d[1].inheritable;
}

static int put(const char *path, const char *text) {
    int fd = open(path, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t size = (ssize_t)strlen(text);
    int ok = write(fd, text, (size_t)size) == size;
    return !close(fd) && ok;
}

static int map_self(void) {
    return put("/proc/self/setgroups", "deny") &&
           put("/proc/self/gid_map", "1000 1000 1") &&
           put("/proc/self/uid_map", "1000 1000 1");
}

static int wait_for(pid_t pid, int expected) {
    int status;
    if (pid <= 1 || waitpid(pid, &status, 0) != pid || !WIFEXITED(status)) return 81;
    int actual = WEXITSTATUS(status);
    return actual == expected ? 0 : actual ? actual : 82;
}

static pid_t nested(int clone3) {
    if (clone3) {
        struct clone_args args = { .flags = CLONE_NEWPID, .exit_signal = SIGCHLD };
        return (pid_t)syscall(SYS_clone3, &args, sizeof(args));
    }
    return (pid_t)syscall(SYS_clone, CLONE_NEWPID | SIGCHLD, NULL, NULL, NULL, 0L);
}

static int narrow(void *unused) {
    (void)unused;
    if (syscall(SYS_chroot, "/proc/self/fdinfo/")) return 41;
    if (syscall(SYS_chdir, "/")) return 42;
    return 90;
}

static int worker(int no_new_privs) {
    if (prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) != no_new_privs) return 61;
    if (getpid() <= 1 || getppid() != 1 || !is_set(admin, admin)) return 50;
    for (int api = 0; api < 2; ++api) {
        pid_t child = nested(api);
        if (child < 0) return 51 + api;
        if (!child) {
            if (prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) != no_new_privs) _exit(62);
            if (getpid() != 1 || getppid() || !is_set(0, 0) || sets(0, 0)) _exit(53);
            if (sets(admin, admin) != -1 || errno != EPERM) _exit(54);
            if (open("/etc/hosts", O_RDONLY) != -1 || errno != ENOENT) _exit(55);
            if (nested(0) != -1 || errno != EPERM) _exit(56);
            _exit(91 + api);
        }
        int rc = wait_for(child, 91 + api);
        if (rc) return rc;
    }
    if (!is_set(admin, admin) || sets(0, 0) || !is_set(0, 0)) return 57;
    if (sets(admin, admin) != -1 || errno != EPERM) return 58;
    if (nested(0) != -1 || errno != EPERM) return 59;
    return 93;
}

static int inside(int no_new_privs) {
    if (getpid() != 1 || getppid() || !map_self() || !is_set(0, 0)) return 20;
    if (sets(admin, admin) != -1 || errno != EPERM) return 21;
    if (no_new_privs && prctl(PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L)) return 22;
    if (unshare(CLONE_NEWUSER) || !is_set(0, 0) || !map_self()) return 23;
    if (prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) != no_new_privs) return 24;
    if (!is_set(admin, admin) || sets(admin, admin)) return 26;
    if (sets(admin | other, admin | other) != -1 || errno != EPERM) return 27;
    if (sets(0, admin) || !is_set(0, admin)) return 28;
    if (nested(0) != -1 || errno != EPERM || sets(admin, admin)) return 29;
    if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_RAISE, CAP_SYS_ADMIN, 0L, 0L) != -1 ||
        errno != EPERM || syscall(SYS_chroot, "/") != -1 || errno != EPERM) return 30;
    if (setuid(0) != -1 || errno != EPERM || getuid() != 1000) return 31;
    int proc = open("/proc", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (proc < 0) return 32;
    int flags = CLONE_FS | CLONE_VM | CLONE_VFORK | CLONE_SETTLS | SIGCHLD;
    pid_t helper = clone(narrow, stack + sizeof(stack), flags, NULL, NULL,
                         tls + sizeof(tls) / 2, NULL);
    int rc = wait_for(helper, 90);
    if (rc) return rc;
    struct stat task;
    if (fstatat(proc, "self/task/", &task, 0) || task.st_nlink != 3 ||
        open("/etc/hosts", O_RDONLY) != -1 || errno != ENOENT) return 33;
    if (sets(admin, admin) || !is_set(admin, admin)) return 34;
    pid_t child = (pid_t)syscall(SYS_fork);
    if (!child) _exit(worker(no_new_privs));
    if (child < 0 || sets(0, 0) || !is_set(0, 0)) return 35;
    if (sets(admin, admin) != -1 || errno != EPERM) return 36;
    rc = wait_for(child, 93);
    return rc ? rc : 94;
}

int main(void) {
    static const char proof[] =
        "private PID scope, no_new_privs inherited, clone and clone3, irreversible drop\n";
    if (!is_set(0, 0) || sets(admin, admin) != -1 || errno != EPERM) return 10;
    for (int restricted = 1; restricted >= 0; --restricted) {
        pid_t pid = (pid_t)syscall(SYS_clone, CLONE_NEWUSER | CLONE_NEWPID | SIGCHLD,
                                   NULL, NULL, NULL, 0L);
        if (!pid) _exit(inside(restricted));
        int rc = wait_for(pid, 94);
        if (rc) return rc;
        if (getuid() != 1000 || !is_set(0, 0) || access("/etc/hosts", R_OK)) return 11;
        if (sets(admin, admin) != -1 || errno != EPERM) return 12;
    }
    return write(STDOUT_FILENO, proof, sizeof(proof) - 1) == (ssize_t)sizeof(proof) - 1 ? 0 : 13;
}
