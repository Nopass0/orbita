/* Linux x86-64 and Orbita. A blocked SIGCHLD must survive socket readiness,
 * then interrupt the empty wait while retaining its original ucontext mask. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

static volatile sig_atomic_t seen, sender;

static void handler(int sig, siginfo_t *info, void *context) {
    ucontext_t *uc = context;
    if (sig == SIGCHLD && info->si_code == CLD_EXITED && info->si_status == 19 &&
        sigismember(&uc->uc_sigmask, SIGCHLD) == 1) {
        sender = info->si_pid;
        seen++;
    }
}

static int queued(int fd, int expected) {
    int count = -1;
    return ioctl(fd, FIONREAD, &count) == 0 && count == expected;
}

static int post(int socket) {
    int fds[2];
    if (pipe2(fds, O_CLOEXEC) || write(fds[1], "p", 1) != 1) return 20;
    if (!queued(fds[0], 1) || !queued(fds[1], 1)) return 22;
    char byte = 'x';
    struct iovec io = {&byte, 1};
    _Alignas(struct cmsghdr) char buf[CMSG_SPACE(sizeof(int))] = {0};
    struct msghdr m = {.msg_iov = &io, .msg_iovlen = 1,
                       .msg_control = buf, .msg_controllen = sizeof(buf)};
    struct cmsghdr *c = CMSG_FIRSTHDR(&m);
    c->cmsg_len = CMSG_LEN(sizeof(int));
    c->cmsg_level = SOL_SOCKET;
    c->cmsg_type = SCM_RIGHTS;
    memcpy(CMSG_DATA(c), &fds[0], sizeof(int));
    return sendmsg(socket, &m, 0) == 1 ? 19 : 21;
}

static int receive(int socket, pid_t pid) {
    struct ucred cred;
    socklen_t len = sizeof(cred);
    if (getsockopt(socket, SOL_SOCKET, SO_PEERCRED, &cred, &len) ||
        len != sizeof(cred) || cred.pid != getpid()) return 30;
    char byte = 0;
    struct iovec io = {&byte, 1};
    _Alignas(struct cmsghdr) char buf[CMSG_SPACE(sizeof(cred)) + CMSG_SPACE(sizeof(int))];
    struct msghdr m = {.msg_iov = &io, .msg_iovlen = 1,
                       .msg_control = buf, .msg_controllen = 24};
    if (!queued(socket, 1)) return 38;
    if (recvmsg(socket, &m, MSG_PEEK | MSG_CMSG_CLOEXEC) != 1 ||
        m.msg_controllen != 24 || m.msg_flags != (MSG_CMSG_CLOEXEC | MSG_CTRUNC)) return 31;
    struct cmsghdr *c = CMSG_FIRSTHDR(&m);
    if (!c || c->cmsg_type != SCM_CREDENTIALS || c->cmsg_len != 24) return 32;
    if (!queued(socket, 1)) return 39;
    m.msg_controllen = sizeof(buf);
    if (recvmsg(socket, &m, MSG_CMSG_CLOEXEC) != 1 || byte != 'x' ||
        m.msg_flags != MSG_CMSG_CLOEXEC || m.msg_controllen != sizeof(buf)) return 33;
    c = CMSG_FIRSTHDR(&m);
    if (!c || c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_CREDENTIALS ||
        c->cmsg_len != CMSG_LEN(sizeof(cred))) return 34;
    memcpy(&cred, CMSG_DATA(c), sizeof(cred));
    if (cred.pid != pid || cred.uid != getuid() || cred.gid != getgid()) return 35;
    c = CMSG_NXTHDR(&m, c);
    if (!c || c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS ||
        c->cmsg_len != CMSG_LEN(sizeof(int)) || CMSG_NXTHDR(&m, c)) return 36;
    int fd;
    memcpy(&fd, CMSG_DATA(c), sizeof(fd));
    if (!queued(socket, 0) || !queued(fd, 1)) return 40;
    if (fcntl(fd, F_GETFD) != FD_CLOEXEC || read(fd, &byte, 1) != 1 ||
        byte != 'p' || !queued(fd, 0) || read(fd, &byte, 1) != 0 || close(fd)) return 37;
    return 0;
}

int main(void) {
    struct sigaction action = {.sa_sigaction = handler, .sa_flags = SA_SIGINFO};
    sigset_t block, mask, after;
    sigemptyset(&action.sa_mask);
    sigemptyset(&block);
    sigaddset(&block, SIGCHLD);
    if (sigaction(SIGCHLD, &action, NULL) || sigprocmask(SIG_BLOCK, &block, &mask)) return 1;
    sigdelset(&mask, SIGCHLD);
    int pair[2], one = 1, ep = epoll_create1(EPOLL_CLOEXEC);
    if (ep < 0 || socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, pair) ||
        setsockopt(pair[0], SOL_SOCKET, SO_PASSCRED, &one, sizeof(one))) return 2;
    struct pollfd p = {.fd = pair[0], .events = POLLIN};
    struct epoll_event e = {.events = EPOLLIN};
    if (epoll_ctl(ep, EPOLL_CTL_ADD, pair[0], &e)) return 3;
    for (int mode = 0; mode < 2; mode++) {
        seen = sender = 0;
        pid_t pid = fork();
        if (pid < 0) return 4;
        if (!pid) _exit(mode ? 19 : post(pair[1]));
        siginfo_t info;
        if (waitid(P_PID, pid, &info, WEXITED | WNOWAIT) ||
            info.si_pid != pid || info.si_status != 19 || seen) return 5;
        struct timespec timeout = {.tv_sec = 1};
        if (!mode) {
            if (ppoll(&p, 1, &timeout, &mask) != 1 || p.revents != POLLIN || seen) return 6;
            int error = receive(pair[0], pid);
            if (error) return error;
        } else if (epoll_pwait(ep, &e, 1, 0, &mask) != 0 || seen) {
            return 7;
        }
        int rc = mode ? epoll_pwait(ep, &e, 1, 1000, &mask) : ppoll(&p, 1, &timeout, &mask);
        if (rc != -1 || errno != EINTR || seen != 1 || sender != pid) return 8;
        if (sigprocmask(SIG_SETMASK, NULL, &after) || sigismember(&after, SIGCHLD) != 1) return 9;
        int status;
        if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status) || WEXITSTATUS(status) != 19)
            return 10;
    }
    if (close(pair[0]) || close(pair[1]) || close(ep)) return 11;
    static const char ok[] = "ppoll epoll_pwait SIGCHLD wait4 socketpair FIONREAD SCM_RIGHTS SCM_CREDENTIALS verified\n";
    return write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1 ? 0 : 12;
}
