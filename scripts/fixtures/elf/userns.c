/* Offline syscall probe for a disposable Orbita ORBIMG command.
 * A local UID of zero is never requested. No changes to any host account,
 * real system file, network setting or parent process are needed. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/auxv.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static const char user_ns[] = "/proc/self/ns/user";
static const char uid_map[] = "/proc/self/uid_map";
static const char gid_map[] = "/proc/self/gid_map";
static const char groups[] = "/proc/self/setgroups";

/* Probe before clone, then verify the child did not alter our policy. */
static int initial_policy(void) {
    if (access(groups, F_OK) || access(groups, R_OK) ||
        access(groups, W_OK) != -1 || errno != EACCES) return 0;
    if (open(groups, O_WRONLY | O_CLOEXEC) != -1 || errno != EACCES) return 0;
    int fd = open(groups, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    char data[8];
    struct stat st;
    int ok = !fstat(fd, &st) && S_ISREG(st.st_mode) && !(st.st_mode & 0222) &&
             read(fd, data, sizeof(data)) == 6 && !memcmp(data, "allow\n", 6);
    return !close(fd) && ok;
}

static int record(const char *path, const char *value, int error) {
    int fd = open(path, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t len = (ssize_t)strlen(value);
    ssize_t wrote = write(fd, value, (size_t)len);
    int ok = error ? (wrote == -1 && errno == error) : (wrote == len);
    return !close(fd) && ok;
}

static int ids(uid_t uid, gid_t gid) {
    uid_t u[3];
    gid_t g[3];
    struct stat st;
    if (getuid() != uid || geteuid() != uid || getgid() != gid || getegid() != gid ||
        getresuid(u, u + 1, u + 2) || getresgid(g, g + 1, g + 2) ||
        stat("/proc/self", &st) || st.st_uid != uid || st.st_gid != gid) return 0;
    for (int k = 0; k < 3; k++) if (u[k] != uid || g[k] != gid) return 0;
    return 1;
}

static int unprivileged(void) {
    struct __user_cap_header_struct header = { _LINUX_CAPABILITY_VERSION_3, 0 };
    struct __user_cap_data_struct caps[2];
    memset(caps, 0xff, sizeof caps);
    if (syscall(SYS_capget, &header, caps)) return 0;
    for (int i = 0; i < 2; i++)
        if (caps[i].effective || caps[i].permitted || caps[i].inheritable) return 0;
    if (syscall(SYS_capset, &header, caps)) return 0;
    caps[0].effective = 1;
    if (syscall(SYS_capset, &header, caps) != -1 || errno != EPERM) return 0;
    if (syscall(SYS_capget, &header, caps) || caps[0].effective) return 0;
    return syscall(SYS_prctl, 39L, 0L, 0L, 0L, 0L) == 1;
}

static int peer(int socket_fd, uid_t uid, gid_t gid) {
    struct ucred u;
    socklen_t n = sizeof u;
    return !getsockopt(socket_fd, SOL_SOCKET, SO_PEERCRED, &u, &n) &&
           n == sizeof u && u.uid == uid && u.gid == gid;
}

static int success(pid_t pid) {
    int status;
    return waitpid(pid, &status, 0) == pid && WIFEXITED(status) && !WEXITSTATUS(status);
}

static int nested(void) {
    if (!ids(37, 42) || !unprivileged()) return 21;
    struct stat before, after, pinned;
    char link[64], expected[64];
    if (access(user_ns, R_OK) || lstat(user_ns, &before) || !S_ISLNK(before.st_mode)) return 25;
    int fd = open(user_ns, O_RDONLY | O_CLOEXEC);
    if (fd < 0 || stat(user_ns, &before) || !S_ISREG(before.st_mode)) return 26;
    if (unshare(CLONE_NEWUSER) || !ids(65534, 65534)) return 22;
    if (fstat(fd, &pinned) || close(fd) || stat(user_ns, &after) ||
        before.st_ino != pinned.st_ino || after.st_ino == before.st_ino) return 27;
    int n = snprintf(expected, sizeof expected, "user:[%llu]", (unsigned long long)after.st_ino);
    if (n <= 0 || n >= (int)sizeof expected || readlink(user_ns, link, sizeof link) != n ||
        memcmp(link, expected, (size_t)n)) return 28;
    if (!record(uid_map, "53 1000 1\n", EPERM) ||
        !record(gid_map, "54 1000 1\n", EPERM) ||
        !record(groups, "allow\n", EPERM) ||
        !record(uid_map, "53 37 1\n", 0) ||
        !record(gid_map, "54 42 1\n", 0)) return 23;
    return ids(53, 54) && unprivileged() ? 0 : 24;
}

static int child(int socket_fd) {
    if (!ids(65534, 65534) || !peer(socket_fd, 65534, 65534)) return 11;
    if (!record(uid_map, "37 999 1\n", EPERM) ||
        !record(gid_map, "42 1000 1\n", EPERM) ||
        !record(uid_map, "37 1000 1\n", 0) || !ids(37, 65534)) return 12;
    if (!record(groups, "deny", 0) ||
        !record(groups, "allow\n", EPERM) ||
        !record(gid_map, "42 1000 1\n", 0)) return 13;
    if (!ids(37, 42) || !peer(socket_fd, 37, 42) || !unprivileged() ||
        !record(uid_map, "38 1000 1\n", EPERM) ||
        !record(gid_map, "43 1000 1\n", EPERM)) return 14;
    if (syscall(SYS_setresuid, 1000, 1000, 1000) != -1 || errno != EPERM) return 15;
    pid_t pid = fork();
    if (pid < 0) return 16;
    if (!pid) _exit(nested());
    if (!success(pid) || !ids(37, 42)) return 18;
    char *args[] = {"orb-userns", "exec", NULL};
    char *env[] = {NULL};
    execve("/proc/self/exe", args, env);
    return 19;
}

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "exec"))
        return ids(37, 42) && unprivileged() &&
               getauxval(AT_UID) == 37 && getauxval(AT_EUID) == 37 &&
               getauxval(AT_GID) == 42 && getauxval(AT_EGID) == 42 ? nested() : 20;
    if (argc != 1 || !ids(1000, 1000) || !initial_policy() ||
        access(uid_map, F_OK) != -1 || errno != ENOENT)
        return 1;
    if (syscall(SYS_prctl, 38L, 1L, 0L, 0L, 0L) || !unprivileged()) return 2;
    int fd[2];
    if (socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, fd)) return 3;
    long pid = syscall(SYS_clone, (long)CLONE_NEWUSER | SIGCHLD, 0L, 0L, 0L, 0L);
    if (pid < 0) return 4;
    if (!pid) _exit(child(fd[0]));
    int status;
    if (waitpid((pid_t)pid, &status, 0) != pid || !WIFEXITED(status)) return 5;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    if (!ids(1000, 1000) || !peer(fd[1], 1000, 1000) || !unprivileged() ||
        !initial_policy() ||
        access(uid_map, F_OK) != -1 || errno != ENOENT ||
        access(gid_map, F_OK) != -1 || errno != ENOENT) return 6;
    if (close(fd[0]) || close(fd[1])) return 7;
    puts("userns mapped 37:42 fork exec verified parent 1000:1000 unchanged");
    return 0;
}
