/* Run the same dynamic PIE on both kernels. Require observable timer
 * expiration, including a real suspended read and edge-triggered poll. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/timerfd.h>
#include <time.h>
#include <unistd.h>

static int empty(int fd) {
    uint64_t ticks;
    return read(fd, &ticks, sizeof ticks) == -1 && errno == EAGAIN;
}

int main(void) {
    int fd = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC | TFD_NONBLOCK);
    if (fd < 0 || fcntl(fd, F_GETFD) != FD_CLOEXEC || !empty(fd)) return 1;
    int alias = dup(fd), ep = epoll_create1(EPOLL_CLOEXEC);
    struct epoll_event event = {.events = EPOLLIN | EPOLLET, .data.u64 = 1234567};
    if (alias < 0 || ep < 0 || epoll_ctl(ep, EPOLL_CTL_ADD, fd, &event)) return 2;
    uint64_t ticks = 0;
    for (int i = 0; i < 2; ++i) {
        struct itimerspec spec = {0};
        if (clock_gettime(CLOCK_MONOTONIC, &spec.it_value)) return 3;
        spec.it_value.tv_nsec += 25000000;
        if (spec.it_value.tv_nsec >= 1000000000) {
            ++spec.it_value.tv_sec;
            spec.it_value.tv_nsec -= 1000000000;
        }
        if (timerfd_settime(alias, TFD_TIMER_ABSTIME, &spec, NULL)) return 4;
        struct epoll_event ready;
        if (epoll_wait(ep, &ready, 1, i ? 2000 : -1) != 1 || ready.data.u64 != 1234567 ||
            ready.events != EPOLLIN || epoll_wait(ep, &ready, 1, 0) != 0) return 5;
        if (read(alias, &ticks, sizeof ticks) != 8 || ticks != 1 || !empty(fd)) return 6;
        if (timerfd_gettime(fd, &spec) || spec.it_value.tv_sec || spec.it_value.tv_nsec)
            return 7;
    }
    if (close(fd) || close(alias) || close(ep)) return 8;
    fd = timerfd_create(CLOCK_BOOTTIME, 0);
    struct itimerspec periodic = {
        .it_value = {.tv_nsec = 50000000}, .it_interval = {.tv_nsec = 15000000}
    };
    if (fd < 0 || timerfd_settime(fd, 0, &periodic, NULL)) return 9;
    if (read(fd, &ticks, sizeof ticks) != 8 || !ticks) return 10;
    struct pollfd poller = {.fd = fd, .events = POLLIN};
    if (poll(&poller, 1, -1) != 1 || poller.revents != POLLIN) return 11;
    struct itimerspec off = {0}, old;
    if (timerfd_settime(fd, 0, &off, &old) || old.it_interval.tv_sec ||
        old.it_interval.tv_nsec != periodic.it_interval.tv_nsec ||
        poll(&poller, 1, 0) != 0 || close(fd)) return 12;
    puts("timerfd absolute periodic dup epoll poll verified");
    return 0;
}
