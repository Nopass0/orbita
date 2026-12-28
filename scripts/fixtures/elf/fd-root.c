/* Guest-only check of Orbita's one-way private fdinfo root. No capability
 * is requested. The initial process must retain its original view. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

static const char path[] = "/proc/self/fdinfo/";
static _Alignas(16) unsigned char stack[65536];
static _Alignas(16) unsigned char tls[65536];
static volatile ino_t root_ino;

static int no_caps(void) {
    struct __user_cap_header_struct header = { _LINUX_CAPABILITY_VERSION_3, 0 };
    struct __user_cap_data_struct data[2];
    if (syscall(SYS_capget, &header, data)) return 0;
    for (int i = 0; i < 2; ++i)
        if (data[i].effective || data[i].permitted || data[i].inheritable) return 0;
    return 1;
}

static int map_id(const char *name, const char *value) {
    int fd = open(name, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t size = (ssize_t)strlen(value);
    int ok = write(fd, value, (size_t)size) == size;
    return !close(fd) && ok;
}

/* Only direct syscall wrappers run while the parent lends its image. */
static int helper(void *opaque) {
    int proc = *(const int *)opaque;
    struct stat before, after;
    if (syscall(SYS_newfstatat, AT_FDCWD, path, &before, 0)) return 31;
    if (syscall(SYS_chroot, path)) return 32;
    if (syscall(SYS_chdir, "/")) return 33;
    if (syscall(SYS_newfstatat, AT_FDCWD, "/", &after, 0) ||
        before.st_ino != after.st_ino || !S_ISDIR(after.st_mode)) return 34;
    int fd = (int)syscall(SYS_openat, AT_FDCWD, "/0", O_RDONLY, 0);
    char prefix[5];
    if (fd < 0 || syscall(SYS_read, fd, prefix, sizeof(prefix)) != 5 ||
        prefix[0] != 'p' || prefix[1] != 'o' || prefix[2] != 's' ||
        prefix[3] != ':' || prefix[4] != '\t' || syscall(SYS_close, fd)) return 35;
    if (syscall(SYS_openat, proc, "self/fdinfo/0", O_RDONLY, 0) != -1 ||
        syscall(SYS_openat, AT_FDCWD, "/etc/hosts", O_RDONLY, 0) != -1 ||
        syscall(SYS_fchdir, proc) != -1) return 36;
    root_ino = after.st_ino;
    return 0;
}

static int inside(void) {
    if (getpid() != 1 || getppid() != 0 || !no_caps()) return 21;
    if (!map_id("/proc/self/uid_map", "1000 1000 1") ||
        !map_id("/proc/self/setgroups", "deny") ||
        !map_id("/proc/self/gid_map", "1000 1000 1")) return 22;
    if (syscall(SYS_chroot, path) != -1 || errno != EPERM) return 23;
    int proc = open("/proc", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    int old = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    int notify = inotify_init1(IN_NONBLOCK | IN_CLOEXEC);
    if (proc < 0 || old < 0 || notify < 0 || inotify_add_watch(notify, "/tmp", IN_CREATE) < 0)
        return 24;
    struct sockaddr_un local = { .sun_family = AF_UNIX, .sun_path = "/tmp/orb-private-root" };
    int server = socket(AF_UNIX, SOCK_STREAM, 0);
    int client = socket(AF_UNIX, SOCK_STREAM, 0);
    if (server < 0 || client < 0 || bind(server, (struct sockaddr *)&local, sizeof(local)) ||
        listen(server, 1)) return 25;
    int pair[2];
    if (socketpair(AF_UNIX, SOCK_SEQPACKET, 0, pair)) return 26;
    int flags = CLONE_FS | CLONE_VM | CLONE_VFORK | CLONE_SETTLS | SIGCHLD;
    pid_t pid = clone(helper, stack + sizeof(stack), flags, &proc, NULL,
                      tls + sizeof(tls) / 2, NULL);
    int status;
    if (pid <= 1 || waitpid(pid, &status, 0) != pid || !WIFEXITED(status)) return 27;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    char buf[256];
    if (!root_ino || !no_caps() || syscall(SYS_getcwd, buf, sizeof(buf)) != 2 ||
        strcmp(buf, "/")) return 37;
    int root = open("/", O_RDONLY | O_DIRECTORY);
    struct stat st;
    if (root < 0 || fstat(root, &st) || st.st_ino != root_ino) return 38;
    /* The original owner exited. The parent's table must not replace it. */
    if (syscall(SYS_getdents64, root, buf, sizeof(buf)) != 48 ||
        memcmp(buf + 19, ".\0", 2) || memcmp(buf + 43, "..\0", 3) ||
        syscall(SYS_getdents64, root, buf, sizeof(buf)) != 0) return 39;
    if (open("/0", O_RDONLY) != -1 || errno != ENOENT) return 40;
    if (open("/proc", O_RDONLY) != -1 || errno != ENOENT) return 41;
    if (openat(proc, "self/fdinfo/0", O_RDONLY) != -1 || errno != EACCES) return 42;
    if (fchdir(old) != -1 || errno != EACCES) return 43;
    if (syscall(SYS_getdents64, old, buf, sizeof(buf)) != -1 || errno != EACCES) return 44;
    if (access("../../etc/hosts", F_OK) != -1 || errno != ENOENT) return 45;
    if (readlink("/proc/self/exe", buf, sizeof(buf)) != -1 || errno != ENOENT) return 46;
    if (rename("/tmp/orb-private-root", "/tmp/renamed") != -1 || errno != EROFS) return 47;
    if (connect(client, (struct sockaddr *)&local, sizeof(local)) != -1 || errno != EACCES)
        return 48;
    if (inotify_add_watch(notify, "/tmp", IN_CREATE) != -1 || errno != EACCES) return 49;
    if (read(notify, buf, sizeof(buf)) != -1 || errno != EACCES) return 50;
    if (syscall(SYS_chroot, "/") != -1 || errno != EPERM) return 51;
    if (write(pair[0], "K", 1) != 1 || read(pair[1], buf, 1) != 1 || buf[0] != 'K') return 52;
    char *argv[] = { "echo", NULL };
    char *env[] = { NULL };
    if (execve("/bin/echo", argv, env) != -1 || errno != EACCES) return 53;
    return 73;
}

int main(void) {
    static const char proof[] =
        "fdinfo root isolated, paths denied, owner gone, IPC intact, capabilities empty\n";
    if (getpid() != 1 || getppid() != 0 || getuid() != 1000 || !no_caps()) return 10;
    if (syscall(SYS_chroot, path) != -1 || errno != EPERM) return 11;
    pid_t pid = (pid_t)syscall(SYS_clone, CLONE_NEWUSER | CLONE_NEWPID | SIGCHLD,
                               NULL, NULL, NULL, 0L);
    if (pid < 0) return 12;
    if (!pid) _exit(inside());
    int status;
    if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status)) return 13;
    if (WEXITSTATUS(status) != 73) return WEXITSTATUS(status) ? WEXITSTATUS(status) : 14;
    if (!no_caps() || access("/etc/hosts", R_OK) || access(path, R_OK | X_OK)) return 15;
    return write(STDOUT_FILENO, proof, sizeof(proof) - 1) == (ssize_t)sizeof(proof) - 1 ? 0 : 16;
}
