/* Guest-only read-only checks of Orbita's process and thread snapshots.
 * A disposable child uses the private, unprivileged UID/GID controls. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static const char self[] = "/proc/self/status";
static const char thread[] = "/proc/thread-self/status";

struct expected {
    const char *name;
    long group, tid, parent, uid, gid, threads, nnp, mode, filters;
};
static struct expected leader, worker;
static int snapshot = -1;

static int field(const char *text, const char *key, const char *value) {
    char line[128];
    int n = snprintf(line, sizeof line, "%s:\t%s\n", key, value);
    if (n < 0 || n >= (int)sizeof line) return 0;
    const char *p = strstr(text, line);
    return p && (p == text || p[-1] == '\n') && !strstr(p + n, line);
}

static int number(const char *text, const char *key, long value) {
    char s[32];
    snprintf(s, sizeof s, "%ld", value);
    return field(text, key, s);
}

static int ids(const char *text, const char *key, long id) {
    char s[64];
    snprintf(s, sizeof s, "%ld\t%ld\t%ld\t%ld", id, id, id, id);
    return field(text, key, s);
}

static int inspect(int fd, const struct expected *e) {
    char data[2048];
    size_t total = 0;
    struct stat st;
    if (fd < 0 || fstat(fd, &st) || !S_ISREG(st.st_mode) ||
        (st.st_mode & 0777) != 0444 || st.st_size != 0) return 0;
    for (;;) {
        if (total + 41 >= sizeof data) return 0;
        ssize_t n = read(fd, data + total, 41);
        if (n < 0) return 0;
        if (!n) break;
        total += (size_t)n;
    }
    data[total] = '\0';
    return !close(fd) && total == strlen(data) &&
        field(data, "Name", e->name) && number(data, "Pid", e->tid) &&
        number(data, "PPid", e->parent) && number(data, "Tgid", e->group) &&
        ids(data, "Uid", e->uid) && ids(data, "Gid", e->gid) &&
        number(data, "Threads", e->threads) && number(data, "NoNewPrivs", e->nnp) &&
        number(data, "Seccomp", e->mode) && number(data, "Seccomp_filters", e->filters);
}

static int check(const char *path, const struct expected *e) {
    return inspect(open(path, O_RDONLY | O_CLOEXEC), e);
}

static void *run(void *unused) {
    (void)unused;
    worker = leader;
    worker.name = "worker";
    worker.tid = syscall(SYS_gettid);
    worker.nnp = 1;
    worker.mode = 2;
    worker.filters = 1;
    if (worker.tid <= 0 || worker.tid == leader.tid ||
        prctl(PR_SET_NAME, worker.name, 0L, 0L, 0L) ||
        prctl(PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L)) return (void *)1;
    struct sock_filter code[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_getuid, 0, 1),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EACCES),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
    };
    struct sock_fprog filter = { 4, code };
    if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0L, &filter) ||
        syscall(SYS_getuid) != -1 || errno != EACCES) return (void *)2;
    char target[64], wanted[64], full[96];
    int len = snprintf(wanted, sizeof wanted, "%ld/task/%ld", worker.group, worker.tid);
    if (len < 0 || len >= (int)sizeof wanted ||
        readlink("/proc/thread-self", target, sizeof target) != len ||
        memcmp(target, wanted, (size_t)len)) return (void *)3;
    snprintf(full, sizeof full, "/proc/%s/status", wanted);
    if (!check(thread, &worker) || !check(full, &worker) || !check(self, &leader))
        return (void *)4;
    snapshot = open(thread, O_RDONLY | O_CLOEXEC);
    return snapshot < 0 ? (void *)5 : NULL;
}

static int set_map(const char *path, const char *value) {
    int fd = open(path, O_WRONLY | O_CLOEXEC);
    size_t n = strlen(value);
    return fd >= 0 && write(fd, value, n) == (ssize_t)n && !close(fd);
}

static int check_child(void) {
    struct expected child = leader;
    child.parent = leader.group;
    child.group = child.tid = syscall(SYS_getpid);
    child.uid = child.gid = 65534;
    if (!check(self, &child) || !check(thread, &child)) return 41;
    if (!set_map("/proc/self/uid_map", "37 1000 1") ||
        !set_map("/proc/self/setgroups", "deny\n") ||
        !set_map("/proc/self/gid_map", "42 1000 1")) return 42;
    child.uid = 37;
    child.gid = 42;
    if (syscall(SYS_getuid) != child.uid || syscall(SYS_getgid) != child.gid ||
        !check(self, &child) || !check(thread, &child)) return 43;
    return 0;
}

int main(void) {
    leader = (struct expected){"leader", syscall(SYS_getpid), syscall(SYS_gettid),
        syscall(SYS_getppid), 1000, 1000, 1, 0, 0, 0};
    if (leader.group <= 0 || leader.tid != leader.group ||
        prctl(PR_SET_NAME, leader.name, 0L, 0L, 0L) ||
        !check(self, &leader) || !check(thread, &leader)) return 1;
    if (open(self, O_WRONLY | O_CLOEXEC) != -1 || errno != EACCES) return 2;
    pid_t child = (pid_t)syscall(SYS_clone, (long)CLONE_NEWUSER | SIGCHLD, 0L, 0L, 0L, 0L);
    if (child < 0) return 3;
    if (!child) _exit(check_child());
    int state;
    if (waitpid(child, &state, 0) != child || !WIFEXITED(state)) return 4;
    if (WEXITSTATUS(state)) return WEXITSTATUS(state);
    if (!check(self, &leader)) return 5;
    pthread_t t;
    void *result = NULL;
    leader.threads = 2;
    if (pthread_create(&t, NULL, run, NULL) || pthread_join(t, &result) || result) return 6;
    leader.threads = 1;
    if (!inspect(snapshot, &worker) || !check(self, &leader)) return 7;
    char path[64];
    snprintf(path, sizeof path, "/proc/self/task/%ld/status", worker.tid);
    if (open(path, O_RDONLY | O_CLOEXEC) != -1 || errno != ENOENT) return 8;
    if (syscall(SYS_getuid) != leader.uid || syscall(SYS_getgid) != leader.gid) return 9;
    puts("status 37:42 child, 1000:1000 parent, 2 threads, isolated policy, snapshot after join");
    return 0;
}
