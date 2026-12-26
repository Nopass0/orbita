/* Compiled from source by the fixture tool. Run only in the Orbita guest. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

int main(void) {
    /* The support probe used by Qt's process launcher. */
    errno = 0;
    if (syscall(SYS_waitid, P_PIDFD, INT_MAX, NULL, WEXITED | WNOHANG, NULL) != -1
        || errno != EBADF) return 1;

    struct { int fd, guard; } out = {-1, 0x1263348};
    pid_t child = syscall(SYS_clone, CLONE_PIDFD | SIGCHLD, NULL, &out.fd, NULL, 0);
    if (child < 0) return 2;
    if (!child) _exit(out.fd == -1 ? 37 : 38);
    if (out.fd < 0 || out.guard != 0x1263348 || fcntl(out.fd, F_GETFD) != FD_CLOEXEC)
        return 3;

    int other = syscall(SYS_pidfd_open, child, 0);
    int alias = dup(out.fd);
    if (other < 0 || alias < 0 || close(out.fd)) return 4;
    int ep = epoll_create1(EPOLL_CLOEXEC);
    struct epoll_event event = {.events = EPOLLET | EPOLLIN, .data.u64 = 0x159a66};
    if (ep < 0 || epoll_ctl(ep, EPOLL_CTL_ADD, other, &event)) return 5;
    struct pollfd item = {.fd = alias, .events = POLLIN};
    if (poll(&item, 1, 5000) != 1 || item.revents != POLLIN) return 6;
    if (epoll_wait(ep, &event, 1, 0) != 1 || !(event.events & EPOLLIN)
        || event.data.u64 != 0x159a66) return 7;
    if (epoll_wait(ep, &event, 1, 0) != 0) return 8;

    siginfo_t info = {0};
    if (waitid(P_PIDFD, alias, &info, WEXITED | WNOWAIT)) return 9;
    if (info.si_pid != child || info.si_signo != SIGCHLD
        || info.si_code != CLD_EXITED || info.si_status != 37) return 10;
    info.si_status = 0;
    if (waitid(P_PIDFD, other, &info, WEXITED) || info.si_status != 37) return 11;
    errno = 0;
    if (waitid(P_PIDFD, alias, &info, WEXITED | WNOHANG) != -1 || errno != ECHILD)
        return 12;
    if (poll(&item, 1, 0) != 1 || !(item.revents & POLLHUP)) return 13;
    if (epoll_wait(ep, &event, 1, 0) != 1 || !(event.events & EPOLLHUP)) return 14;
    close(ep);
    close(alias);
    close(other);
    puts("pidfd exit 37 observed twice and reaped once");
    return 0;
}
