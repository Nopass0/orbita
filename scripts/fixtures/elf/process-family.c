/* Orbita x86-64 guest test. No spin delays or sleep-based synchronization.
 * Hold ten different private images until all children have reported in.
 * Reap them and reuse the slots for ten independent PID namespaces. */
#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

enum { CHILDREN = 10 };
static volatile uint32_t marker = 0x52544f42;

static int one(int fd, unsigned char *out) {
    struct pollfd item = {.fd = fd, .events = POLLIN};
    int rc;
    do {
        rc = poll(&item, 1, 30000);
    } while (rc < 0 && errno == EINTR);
    return rc == 1 && (item.revents & POLLIN) && read(fd, out, 1) == 1;
}

static int child(int private_pid, int index, int ready[2], int gate[2], pid_t outer) {
    if (close(ready[0]) || close(gate[1])) return 31;
    if (private_pid) {
        if (getpid() != 1 || getppid() != 0) return 32;
    } else if (getpid() <= outer || getppid() != outer) {
        return 33;
    }
    if (marker != 0x52544f42) return 34;
    marker = (uint32_t)index;
    unsigned char b = (unsigned char)index;
    if (write(ready[1], &b, 1) != 1 || close(ready[1])) return 35;
    if (!one(gate[0], &b) || b != 0x5a || close(gate[0])) return 36;
    return marker == (uint32_t)index ? 60 + index : 37;
}

static int batch(int private_pid) {
    int ready[2], gate[2];
    if (pipe(ready) || pipe(gate)) return 11;
    pid_t ids[CHILDREN], outer = getpid();
    for (int i = 0; i < CHILDREN; ++i) {
        pid_t id = private_pid ?
            (pid_t)syscall(SYS_clone, CLONE_NEWUSER | CLONE_NEWPID | SIGCHLD, NULL, NULL, NULL, 0L) :
            (pid_t)syscall(SYS_fork);
        if (id < 0) return 12;
        if (!id) _exit(child(private_pid, i, ready, gate, outer));
        if (i && id <= ids[i-1]) return 13;
        ids[i] = id;
        /* No single child may complete before the family reaches capacity. */
        unsigned char index = 255;
        if (!one(ready[0], &index) || index != (unsigned char)i) return 14;
        if (marker != 0x52544f42 || waitpid(id, NULL, WNOHANG) != 0) return 15;
    }
    if (close(ready[1]) || close(ready[0]) || close(gate[0])) return 16;
    pid_t extra = (pid_t)syscall(SYS_fork);
    if (!extra) _exit(38);
    if (extra != -1 || errno != EAGAIN) return 17;
    marker = 0;
    for (int i = 0; i < CHILDREN; ++i) {
        unsigned char b = 0x5a;
        if (write(gate[1], &b, 1) != 1) return 18;
    }
    if (close(gate[1])) return 19;
    for (int i = CHILDREN - 1; i >= 0; --i) {
        int status;
        if (waitpid(ids[i], &status, 0) != ids[i] || !WIFEXITED(status)) return 20;
        if (WEXITSTATUS(status) != 60 + i) return WEXITSTATUS(status) ? WEXITSTATUS(status) : 21;
    }
    if (marker != 0 || waitpid(-1, NULL, WNOHANG) != -1 || errno != ECHILD) return 22;
    marker = 0x52544f42;
    return 0;
}

int main(void) {
    static const char proof[] =
        "10 live forks, 10 PID scopes, isolated pages, NPROC limit and slot reuse verified\n";
    struct rlimit limit;
    if (getrlimit(RLIMIT_NPROC, &limit) || limit.rlim_cur < CHILDREN + 1) return 2;
    limit.rlim_cur = CHILDREN + 1;
    if (setrlimit(RLIMIT_NPROC, &limit)) return 3;
    int status = batch(0);
    if (status) return status;
    status = batch(1);
    if (status) return 100 + status;
    return write(STDOUT_FILENO, proof, sizeof(proof)-1) == (ssize_t)sizeof(proof)-1 ? 0 : 4;
}
