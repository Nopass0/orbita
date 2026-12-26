/* Run with TinyCC in the guest. The two middle pages straddle a PDE. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

enum { PAGE = 4096, BLOCK = 2 * 1024 * 1024, ROUNDS = 1250 };

static long long micros(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return -1;
    return (long long)now.tv_sec * 1000000 + now.tv_nsec / 1000;
}

static int allocate_test(void) {
    const char *path = "/tmp/allocate-test";
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || write(fd, "or", 2) != 2) return 41;
    /* Linux FALLOC_FL_KEEP_SIZE reserves storage without extending EOF. */
    if (syscall(SYS_fallocate, fd, 1, PAGE, PAGE)) return 42;
    char byte;
    if (pread(fd, &byte, 1, 2) != 0) return 43;
    if (syscall(SYS_fallocate, fd, 0, PAGE, PAGE) ||
        syscall(SYS_fallocate, fd, 0, 0, 1)) return 44;
    if (lseek(fd, 0, SEEK_CUR) != 2 || lseek(fd, 0, SEEK_END) != 2 * PAGE) return 45;
    if (pread(fd, &byte, 1, 1) != 1 || byte != 'r' ||
        pread(fd, &byte, 1, 2 * PAGE - 1) != 1 || byte != 0) return 46;
    if (close(fd) || unlink(path)) return 47;
    puts("fallocate reserve and zero extension verified");
    return 0;
}

static int sync_test(void) {
    const char *path = "/tmp/sync-test";
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || ftruncate(fd, PAGE + 1)) return 34;
    volatile unsigned char *rw = mmap(NULL, PAGE, PROT_READ | PROT_WRITE,
                                      MAP_SHARED, fd, PAGE);
    if (rw == MAP_FAILED) return 35;
    unsigned char value[2];
    rw[0] = 77;
    rw[1] = 88;
    if (msync((void *)rw, 1, MS_SYNC) ||
        pread(fd, value, 2, PAGE) != 1 || value[0] != 77) return 36;
    rw[0] = 81;
    if (mprotect((void *)rw, PAGE, PROT_NONE) ||
        pread(fd, value, 2, PAGE) != 1 || value[0] != 81) return 37;
    if (mprotect((void *)rw, PAGE, PROT_READ | PROT_WRITE)) return 38;
    rw[0] = 92;
    if (munmap((void *)rw, PAGE) ||
        pread(fd, value, 2, PAGE) != 1 || value[0] != 92) return 39;
    if (close(fd) || unlink(path)) return 40;
    puts("shared mmap writeback verified");
    return 0;
}

#ifndef __TINYC__
#include <pthread.h>
#include <sched.h>
#include <sys/resource.h>

static int scheduler_test(void) {
    struct sched_param param = { .sched_priority = 1234 };
    int policy = -1;
    pid_t tid = (pid_t)syscall(SYS_gettid);
    if (syscall(SYS_getpriority, PRIO_PROCESS, tid) != 20 ||
        getpriority(PRIO_PROCESS, 0) != 0 || setpriority(PRIO_PROCESS, 0, 0) ||
        setpriority(PRIO_PROCESS, 0, -1) != -1 || errno != EACCES) return 79;
    if (sched_getparam(tid, &param) || param.sched_priority ||
        sched_getscheduler(tid) != SCHED_OTHER) return 80;
    if (pthread_getschedparam(pthread_self(), &policy, &param) ||
        policy != SCHED_OTHER || param.sched_priority) return 81;
    if (sched_getparam((pid_t)2147483647, &param) != -1 || errno != ESRCH) return 82;
    puts("ELF per-thread scheduling queries verified");
    return 0;
}

/* The standalone PIE has immutable PT_LOAD pages. tcc -run instead
 * creates data in its compilation arena. Read through volatile addresses,
 * and use Linux read(2) to copy to each page after it becomes writable. */
static const unsigned char image[2 * PAGE] __attribute__((aligned(PAGE))) = {
    [0] = 19, [PAGE - 1] = 71, [PAGE] = 42, [2 * PAGE - 1] = 33
};

static int original_image(void) {
    const volatile unsigned char *data = image;
    return data[0] == 19 && data[PAGE - 1] == 71 && data[PAGE] == 42 &&
           data[2 * PAGE - 1] == 33;
}

static int private_image(void) {
    const volatile unsigned char *data = image;
    if (!original_image()) return 70;
    if (mprotect((void *)(data + PAGE), PAGE, PROT_NONE)) return 71;
    if (mprotect((void *)data, 2 * PAGE, PROT_READ | PROT_WRITE)) return 72;
    if (!original_image()) return 73;
    int fd = open("/dev/zero", O_RDONLY);
    if (fd < 0 || read(fd, (void *)data, 1) != 1 ||
        read(fd, (void *)(data + 2 * PAGE - 1), 1) != 1 || close(fd)) return 74;
    if (mprotect((void *)data, 2 * PAGE, PROT_READ)) return 75;
    return !data[0] && !data[2 * PAGE - 1] ? 0 : 76;
}
#endif

static int alias_test(void) {
    const char *path = "/tmp/shared-test";
    int writer = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (writer < 0 || ftruncate(writer, 2 * PAGE)) return 21;
    int reader = open(path, O_RDONLY);
    if (reader < 0) return 22;
    volatile unsigned char *rx = mmap(NULL, PAGE, PROT_READ | PROT_EXEC,
                                      MAP_SHARED, reader, PAGE);
    volatile unsigned char *copy = mmap(NULL, PAGE, PROT_READ | PROT_WRITE,
                                        MAP_PRIVATE, reader, PAGE);
    if (rx == MAP_FAILED || copy == MAP_FAILED || unlink(path)) return 23;
    volatile unsigned char *rw = mmap(NULL, 2 * PAGE, PROT_READ | PROT_WRITE,
                                      MAP_SHARED, writer, 0);
    volatile unsigned char *anon = mmap(NULL, PAGE, PROT_READ | PROT_WRITE,
                                        MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    if (rw == MAP_FAILED || anon == MAP_FAILED || close(reader) || close(writer)) return 24;
    rw[PAGE] = 42;
    if (rx[0] != 42 || copy[0] != 0) return 25;
    if (mprotect((void *)rx, PAGE, PROT_WRITE) != -1 || errno != EACCES) return 26;
    pid_t pid = fork();
    if (pid < 0) return 27;
    if (pid == 0) {
#ifndef __TINYC__
        int rc = private_image();
        if (rc) _exit(rc);
#endif
        rw[PAGE] = 73;
        anon[0] = 41;
        copy[0] = 39;
        if (munmap((void *)rw, 2 * PAGE)) _exit(28);
        _exit(rx[0] == 73 ? 0 : 29);
    }
    int status;
    if (waitpid(pid, &status, 0) != pid || status != 0) return 30;
#ifndef __TINYC__
    if (!original_image()) return 77;
    puts("private image fork isolation verified");
#endif
    if (rx[0] != 73 || rw[PAGE] != 73 || anon[0] != 41 || copy[0] != 0) return 31;
    if (munmap((void *)rw, 2 * PAGE) || rx[0] != 73) return 32;
    if (munmap((void *)rx, PAGE) || munmap((void *)copy, PAGE) ||
        munmap((void *)anon, PAGE)) return 33;
    puts("shared mmap aliases and fork verified");
    return 0;
}

/* The old child address space is destroyed by exec. A repeated mmap of
 * the descriptor must still see the parent's live page at the same file
 * offset. Neither branch calls msync. No pathname survives the unlink. */
enum { DATA = 33, READER = 34 };

static int import_test(void) {
#ifndef __TINYC__
    int rc = private_image();
    if (rc) return rc;
#endif
    int rw = PROT_READ | PROT_WRITE;
    if (mmap(NULL, PAGE, rw, MAP_SHARED, READER, PAGE) != MAP_FAILED ||
        errno != EACCES) return 51;
    volatile unsigned char *span = mmap(NULL, 3 * PAGE, rw, MAP_SHARED, DATA, 0);
    if (span == MAP_FAILED || close(DATA) || close(READER)) return 52;
    if (span[0] || span[PAGE] != 42 || span[2 * PAGE]) return 53;
    span[PAGE] = 73;
    span[2 * PAGE - 1] = 86;
    return munmap((void *)span, 3 * PAGE) ? 54 : 0;
}

static int reopen_test(void) {
    const char *path = "/tmp/reopen-test";
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || ftruncate(fd, 3 * PAGE) || dup2(fd, DATA) < 0 || close(fd)) return 55;
    fd = open(path, O_RDONLY);
    if (fd < 0 || dup2(fd, READER) < 0 || close(fd) || unlink(path)) return 56;
    volatile unsigned char *page = mmap(NULL, PAGE, PROT_READ | PROT_WRITE,
                                        MAP_SHARED, DATA, PAGE);
    if (page == MAP_FAILED) return 57;
    page[0] = 42;
    pid_t pid = fork();
    if (pid < 0) return 58;
    if (!pid) {
#ifdef __TINYC__
        execl("/usr/bin/tcc", "tcc", "-run", "/tmp/protect.c", "child", (char *)NULL);
#else
        execl("/home/protect", "protect", "child", (char *)NULL);
#endif
        _exit(59);
    }
    int status;
    if (close(DATA) || close(READER) || waitpid(pid, &status, 0) != pid ||
        !WIFEXITED(status)) return 60;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    if (page[0] != 73 || page[PAGE - 1] != 86 || munmap((void *)page, PAGE)) return 61;
#ifndef __TINYC__
    if (!original_image()) return 78;
    puts("private image exec isolation verified");
#endif
    puts("shared mmap remap after exec verified");
    return 0;
}

/* Linux ABI values are stable across musl versions. */
static int memfd_test(void) {
    enum { ADD = 1033, GET = 1034, FINAL = 1, SHRINK = 2, GROW = 4, WRITE = 8, EXEC = 32 };
    int fd = syscall(SYS_memfd_create, "orbit-ipc", 11);
    if (fd < 0 || !(fcntl(fd, F_GETFD) & FD_CLOEXEC) || fcntl(fd, GET) != EXEC) return 62;
    int peer = dup(fd);
    if (peer < 0 || ftruncate(fd, PAGE) || fcntl(fd, ADD, SHRINK | GROW)) return 63;
    if (fcntl(peer, GET) != (EXEC | SHRINK | GROW)) return 64;
    if (ftruncate(peer, PAGE + 1) != -1 || errno != EPERM ||
        ftruncate(peer, PAGE - 1) != -1 || errno != EPERM) return 65;
    volatile unsigned char *data = mmap(NULL, PAGE, PROT_READ | PROT_WRITE,
                                        MAP_SHARED, peer, 0);
    if (data == MAP_FAILED || fcntl(fd, ADD, WRITE) != -1 || errno != EBUSY) return 66;
    data[0] = 79;
    if (munmap((void *)data, PAGE) || fcntl(fd, ADD, WRITE | FINAL)) return 67;
    if (write(peer, "x", 1) != -1 || errno != EPERM) return 68;
    unsigned char readback;
    if (close(fd) || pread(peer, &readback, 1, 0) != 1 || readback != 79 || close(peer)) return 69;
    puts("memfd shared bytes and seals verified");
    return 0;
}

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "child")) return import_test();
    int flags = MAP_PRIVATE | MAP_ANONYMOUS;
    int rw = PROT_READ | PROT_WRITE;
    char *area = mmap(NULL, 2 * BLOCK, PROT_NONE, flags, -1, 0);
    if (area == MAP_FAILED) return 1;
    uintptr_t edge = ((uintptr_t)area + 2 * PAGE + BLOCK - 1) & ~(uintptr_t)(BLOCK - 1);
    char *pages = (char *)(edge - PAGE);
    volatile unsigned char *data = (volatile unsigned char *)pages;
    if (mprotect(pages - PAGE, 4 * PAGE, rw)) return 2;
    data[-1] = 17;
    data[2 * PAGE] = 23;
    long long start = micros();
    if (start < 0) return 3;
    for (unsigned i = 0; i < ROUNDS; ++i) {
        size_t length = (1 + (i & 1)) * PAGE;
        unsigned char n = (unsigned char)i;
        data[0] = n;
        data[PAGE] = n ^ 87;
        if (mprotect(pages, length, PROT_READ)) return 4;
        if (data[0] != n || data[PAGE] != (n ^ 87)) return 5;
        if (mprotect(pages, length, rw)) return 6;
    }
    long long elapsed = micros() - start;
    if (elapsed < 0) return 7;
    printf("mprotect transitions 2500 elapsed_us %lld\n", elapsed);

    if (mprotect(pages - PAGE, 4 * PAGE, PROT_NONE) ||
        mprotect(pages - PAGE, 4 * PAGE, rw)) return 8;
    if (data[-1] != 17 || data[2 * PAGE] != 23) return 9;
    if (munmap(pages + PAGE, PAGE)) return 10;
    if (mprotect(pages, 2 * PAGE, PROT_READ) != -1 || errno != ENOMEM) return 11;
    data[0] = 42;
    if (mmap(pages + PAGE, PAGE, rw, flags, -1, 0) != pages + PAGE) return 12;
    if (data[0] != 42 || data[PAGE] != 0 || data[2 * PAGE] != 23) return 13;
    if (munmap(area, 2 * BLOCK)) return 14;
    puts("mprotect boundary and hole verified");
#ifndef __TINYC__
    int scheduling = scheduler_test();
    if (scheduling) return scheduling;
#endif
    int rc = alias_test();
    if (!rc) rc = sync_test();
    if (!rc) rc = allocate_test();
    if (!rc) rc = reopen_test();
    return rc ? rc : memfd_test();
}
