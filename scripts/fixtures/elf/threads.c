/* Guest-only view of the calling Linux process. A second thread stays
 * alive while the main thread checks the directory, then exits normally. */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static int ready[2], finish[2];

static void *worker(void *unused) {
    (void)unused;
    pid_t id = gettid();
    char done;
    if (write(ready[1], &id, sizeof id) != sizeof id ||
        read(finish[0], &done, 1) != 1)
        return (void *)1;
    return NULL;
}

static int check(int proc, int expected, pid_t sibling) {
    struct stat st;
    if (fstatat(proc, "self/task/", &st, 0) || !S_ISDIR(st.st_mode) ||
        st.st_nlink != (nlink_t)(expected + 2)) return 1;
    int fd = openat(proc, "self/task/", O_DIRECTORY | O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 2;
    DIR *dir = fdopendir(fd);
    if (!dir) return 3;
    char main_name[32], worker_name[32];
    snprintf(main_name, sizeof main_name, "%d", gettid());
    snprintf(worker_name, sizeof worker_name, "%d", sibling);
    unsigned seen = 0;
    int total = 0;
    for (struct dirent *d; (d = readdir(dir));) {
        if (!strcmp(d->d_name, ".") || !strcmp(d->d_name, "..")) continue;
        if (d->d_type != DT_DIR || fstatat(fd, d->d_name, &st, 0) ||
            !S_ISDIR(st.st_mode) || d->d_ino != st.st_ino) return 4;
        ++total;
        if (!strcmp(d->d_name, main_name)) seen |= 1;
        if (sibling && !strcmp(d->d_name, worker_name)) seen |= 2;
    }
    if (sibling && expected == 1 &&
        (!fstatat(fd, worker_name, &st, 0) || errno != ENOENT)) return 5;
    if (closedir(dir)) return 6;
    if (total != expected || seen != (expected == 2 ? 3u : 1u)) return 7;
    return 0;
}

int main(void) {
    int proc = open("/proc", O_DIRECTORY | O_RDONLY | O_CLOEXEC);
    if (proc < 0) return 10;
    int status = check(proc, 1, 0);
    if (status) return 10 + status;
    pthread_t t;
    if (pipe(ready) || pipe(finish) || pthread_create(&t, NULL, worker, NULL)) return 20;
    pid_t tid = 0;
    if (read(ready[0], &tid, sizeof tid) != sizeof tid || tid <= 0 || tid == gettid()) return 21;
    status = check(proc, 2, tid);
    if (status) return 30 + status;
    void *out;
    if (write(finish[1], "x", 1) != 1 || pthread_join(t, &out) || out) return 40;
    status = check(proc, 1, tid);
    if (status) return 50 + status;
    close(proc);
    puts("proc task 1 2 1 links 3 4 3 joined");
    return 0;
}
