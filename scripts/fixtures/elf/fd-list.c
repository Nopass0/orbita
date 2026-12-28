/* Guest-only test. The list must expose a real retained directory, including
 * its correct type and inode, while permitting no traversal through it. */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static _Alignas(16) unsigned char stack[65536];
static _Alignas(16) unsigned char tls[65536];

static int map_id(const char *name, const char *value) {
    int fd = open(name, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t len = (ssize_t)strlen(value);
    int ok = write(fd, value, (size_t)len) == len;
    return !close(fd) && ok;
}

static int narrow(void *unused) {
    (void)unused;
    if (syscall(SYS_chroot, "/proc/self/fdinfo/")) return 31;
    if (syscall(SYS_chdir, "/")) return 32;
    return 0;
}

/* Enumerate every entry using the libc directory API, with the same proc
 * handle across scans. A closed descriptor must vanish from the next scan. */
static int inspect(int proc, int outer, int pidfd, int event) {
    int list = openat(proc, "self/fd/", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (list < 0) return 41;
    DIR *dir = fdopendir(list);
    if (!dir) return 42;
    unsigned seen = 0;
    char buf[256];
    for (;;) {
        errno = 0;
        struct dirent *entry = readdir(dir);
        if (!entry) {
            if (errno) return 43;
            break;
        }
        const char *name = entry->d_name;
        if (!strcmp(name, ".") || !strcmp(name, "..")) continue;
        char *end = NULL;
        long number = strtol(name, &end, 10);
        if (*end || number < 0 || number > INT32_MAX || entry->d_type != DT_LNK) return 44;
        int fd = (int)number;
        struct stat st, link, actual;
        if (fstatat(list, name, &st, 0) || fstat(fd, &actual)) return 45;
        if (st.st_ino != actual.st_ino || st.st_mode != actual.st_mode) return 46;
        if (fstatat(list, name, &link, AT_SYMLINK_NOFOLLOW) || !S_ISLNK(link.st_mode) ||
            link.st_ino != entry->d_ino) return 47;
        if (openat(list, name, O_RDONLY) >= 0 ||
            readlinkat(list, name, buf, sizeof(buf)) >= 0) return 48;
        if (fd == list || fd == proc || fd == outer) {
            if (!S_ISDIR(st.st_mode)) return 49;
            seen |= fd == list ? 1u : fd == proc ? 2u : 4u;
        } else {
            if (S_ISDIR(st.st_mode)) return 50;
            if (fd == pidfd) seen |= 8u;
            if (fd == event) seen |= 16u;
        }
    }
    if (seen != (outer >= 0 ? 31u : 27u)) return 51;
    if (fchdir(list) != -1 || errno != EACCES || closedir(dir)) return 52;
    struct stat threads;
    if (getpid() == 1) {
        if (fstatat(proc, "self/task/", &threads, 0) || !S_ISDIR(threads.st_mode) ||
            threads.st_nlink != 3) return 53;
    } else if (fstatat(proc, "self/task/", &threads, 0) != -1 || errno != EACCES) {
        return 55;
    }
    if (openat(proc, "self/task/", O_RDONLY | O_DIRECTORY) != -1 ||
        openat(proc, "self/fd/0", O_RDONLY) != -1 ||
        open("/proc/self/fd", O_RDONLY | O_DIRECTORY) != -1) return 54;
    return 0;
}

static int inside(void) {
    if (getpid() != 1 || getppid() != 0) return 21;
    if (!map_id("/proc/self/setgroups", "deny") ||
        !map_id("/proc/self/gid_map", "1000 1000 1") ||
        !map_id("/proc/self/uid_map", "1000 1000 1")) return 22;
    int proc = open("/proc/", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    int outer = open("/etc", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    int pidfd = (int)syscall(SYS_pidfd_open, getpid(), 0);
    int event = eventfd(0, EFD_CLOEXEC);
    if (proc < 0 || outer < 0 || pidfd < 0 || event < 0) return 23;
    int flags = CLONE_FS | CLONE_VM | CLONE_VFORK | CLONE_SETTLS | SIGCHLD;
    pid_t helper = clone(narrow, stack + sizeof(stack), flags, NULL, NULL,
                         tls + sizeof(tls) / 2, NULL);
    int status;
    if (helper <= 1 || waitpid(helper, &status, 0) != helper || !WIFEXITED(status)) return 24;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    if (openat(outer, "hosts", O_RDONLY) != -1 || fchdir(outer) != -1) return 25;
    /* A read-only repeat open must answer only for our own thread group.
     * Its source fd remains alive for the independent full audit below. */
    int query = openat(proc, ".", O_DIRECTORY | O_RDONLY | O_CLOEXEC);
    if (query < 0 || query == proc || fcntl(query, F_GETFD) != FD_CLOEXEC) return 81;
    struct stat task;
    if (fstatat(query, "self/task/", &task, 0) || !S_ISDIR(task.st_mode) ||
        task.st_nlink != 3) return 82;
    if (fchdir(query) != -1 || openat(query, "self/task/", O_DIRECTORY) != -1 ||
        openat(query, "self/fd/", O_DIRECTORY) != -1 ||
        openat(query, "../etc/hosts", O_RDONLY) != -1 ||
        openat(outer, ".", O_DIRECTORY) != -1) return 83;
    if (close(query)) return 84;
    /* A child gets its own listing from the inherited proc handle. Its
     * private close must not hide the directory in the parent's listing. */
    pid_t child = (pid_t)syscall(SYS_fork);
    if (child < 0) return 85;
    if (!child) {
        if (close(outer)) _exit(86);
        _exit(inspect(proc, -1, pidfd, event));
    }
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status)) return 87;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    int result = inspect(proc, outer, pidfd, event);
    if (result) return result;
    if (close(outer)) return 26;
    result = inspect(proc, -1, pidfd, event);
    if (result) return result + 20;
    if (close(proc) || close(pidfd) || close(event)) return 27;
    return 90;
}

int main(void) {
    static const char proof[] =
        "fd list complete, retained directory detected then closed, no name access\n";
    pid_t pid = (pid_t)syscall(SYS_clone, CLONE_NEWUSER | CLONE_NEWPID | SIGCHLD,
                               NULL, NULL, NULL, 0L);
    if (pid < 0) return 11;
    if (!pid) _exit(inside());
    int status;
    if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status)) return 12;
    if (WEXITSTATUS(status) != 90) return WEXITSTATUS(status) ? WEXITSTATUS(status) : 13;
    if (access("/etc/hosts", R_OK)) return 14;
    return write(STDOUT_FILENO, proof, sizeof(proof) - 1) == (ssize_t)sizeof(proof) - 1 ? 0 : 15;
}
