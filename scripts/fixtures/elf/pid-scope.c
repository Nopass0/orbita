/* Guest-only process and socket contract. The parent waits before reading
 * its queued credential so PID translation cannot depend on a live sender. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <signal.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static const char ns[] = "/proc/self/ns/pid";

static int set_map(const char *name, const char *value) {
    int fd = open(name, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    ssize_t n = write(fd, value, strlen(value));
    return !close(fd) && n == (ssize_t)strlen(value);
}

static int inside(int out, int inherited, ino_t original) {
    if (getpid() != 1 || getppid() != 0 || syscall(SYS_gettid) != 1) return 21;
    struct stat st;
    if (fstat(inherited, &st) || st.st_ino != original) return 22;
    if (stat(ns, &st) || st.st_ino == original || !S_ISREG(st.st_mode)) return 23;
    int proc = open("/proc", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (proc < 0 || fstatat(proc, "self/task/", &st, 0) ||
        st.st_nlink != 3 || close(proc)) return 24;
    if (!set_map("/proc/self/uid_map", "1000 1000 1") ||
        !set_map("/proc/self/setgroups", "deny") ||
        !set_map("/proc/self/gid_map", "1000 1000 1")) return 25;
    struct ucred peer;
    socklen_t length = sizeof(peer);
    if (getsockopt(out, SOL_SOCKET, SO_PEERCRED, &peer, &length) ||
        length != sizeof(peer) || peer.pid != 0) return 26;
    pid_t member = fork();
    if (member < 0) return 27;
    if (!member) _exit(getpid() > 1 && getppid() == 1 ? 39 : 40);
    int status;
    if (member <= 1 || waitpid(member, &status, 0) != member ||
        !WIFEXITED(status) || WEXITSTATUS(status) != 39) return 28;
    if (write(out, "P", 1) != 1) return 29;
    return 0;
}

int main(void) {
    static const char success[] =
        "PID namespace init 1, parent 0, inner wait, outer SCM_CREDENTIALS after reap\n";
    struct stat st;
    int inherited = open(ns, O_RDONLY | O_CLOEXEC);
    if (inherited < 0 || fstat(inherited, &st)) return 10;
    ino_t original = st.st_ino;
    int pair[2], yes = 1;
    if (socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, pair) ||
        setsockopt(pair[0], SOL_SOCKET, SO_PASSCRED, &yes, sizeof(yes))) return 11;
    pid_t child = (pid_t)syscall(SYS_clone, CLONE_NEWUSER | CLONE_NEWPID | SIGCHLD,
                                 NULL, NULL, NULL, 0L);
    if (child < 0) return 12;
    if (!child) {
        close(pair[0]);
        _exit(inside(pair[1], inherited, original));
    }
    close(pair[1]);
    int status;
    if (child <= 1 || waitpid(child, &status, 0) != child || !WIFEXITED(status)) return 13;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    if (stat(ns, &st) || st.st_ino != original) return 14;
    if (waitpid(-1, &status, WNOHANG) != -1 || errno != ECHILD) return 15;
    char data = 0;
    union {
        struct cmsghdr align;
        unsigned char bytes[CMSG_SPACE(sizeof(struct ucred))];
    } control;
    struct iovec iov = { &data, 1 };
    struct msghdr msg = { .msg_iov = &iov, .msg_iovlen = 1,
        .msg_control = control.bytes, .msg_controllen = sizeof(control.bytes) };
    if (recvmsg(pair[0], &msg, 0) != 1 || data != 'P' ||
        msg.msg_flags & (MSG_CTRUNC | MSG_TRUNC)) return 16;
    struct cmsghdr *cmsg = CMSG_FIRSTHDR(&msg);
    if (!cmsg || cmsg->cmsg_level != SOL_SOCKET || cmsg->cmsg_type != SCM_CREDENTIALS ||
        cmsg->cmsg_len != CMSG_LEN(sizeof(struct ucred))) return 17;
    struct ucred sender;
    memcpy(&sender, CMSG_DATA(cmsg), sizeof(sender));
    if (sender.pid != child || sender.uid != getuid() || sender.gid != getgid()) return 18;
    if (close(inherited) || close(pair[0])) return 19;
    return write(STDOUT_FILENO, success, sizeof(success)-1) == (ssize_t)sizeof(success)-1 ? 0 : 20;
}
