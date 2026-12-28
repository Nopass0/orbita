/* Run as an offline, private Orbita command or in the compiler fixture. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

static const char *path = "/tmp/orbita.sock";
static const char *alias = "/tmp/orbita.link";

/* musl's installed headers include the syscall numbers, not linux/futex.h. */
enum { LOCK_PI = 6, UNLOCK_PI = 7, TRYLOCK_PI = 8, PRIVATE = 128 };
static volatile unsigned pi;

static int check_proc(void) {
    char first, exe[128];
    int fd = open("/proc/self/cmdline", O_RDONLY);
    if (fd < 0 || read(fd, &first, 1) != 1 || close(fd)) return 41;
    if (readlink("/proc/self/exe", exe, sizeof exe) <= 0) return 42;
    if (open("/proc/self/cmdline", O_WRONLY) != -1 || errno != EACCES) return 43;
    int dir = open("/proc/self", O_RDONLY | O_DIRECTORY);
    if (dir < 0) return 44;
    if (openat(dir, "orbita-probe", O_CREAT | O_WRONLY, 0600) != -1 ||
        errno != EACCES) return 45;
    if (openat(dir, "orbita-probe", O_RDONLY) != -1 || errno != ENOENT) return 46;
    return close(dir) ? 47 : 0;
}

static int futex(int op) {
    return syscall(SYS_futex, &pi, op | PRIVATE, 0, NULL, NULL, 0);
}

static void *contender(void *unused) {
    (void)unused;
    if (futex(TRYLOCK_PI) != -1 || errno != EAGAIN) return (void *)1;
    if (futex(LOCK_PI)) return (void *)2;
    if ((pi & 0x3fffffffU) != (unsigned)syscall(SYS_gettid)) return (void *)3;
    if (futex(UNLOCK_PI)) return (void *)4;
    return NULL;
}

static int check_pi(void) {
    pthread_mutexattr_t attr;
    pthread_mutex_t mutex;
    if (pthread_mutexattr_init(&attr) ||
        pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_INHERIT) ||
        pthread_mutex_init(&mutex, &attr) || pthread_mutexattr_destroy(&attr)) return 31;
    if (pthread_mutex_lock(&mutex) || pthread_mutex_unlock(&mutex) ||
        pthread_mutex_destroy(&mutex)) return 32;

    pthread_t thread;
    if (futex(LOCK_PI) || pi != (unsigned)syscall(SYS_gettid)) return 33;
    if (pthread_create(&thread, NULL, contender, NULL)) return 34;
    for (int i = 0; i < 1000 && !(pi & 0x80000000U); ++i) sched_yield();
    if (!(pi & 0x80000000U) || futex(UNLOCK_PI)) return 35;
    void *result;
    if (pthread_join(thread, &result) || result || pi) return 36;
    puts("PI futex ownership transferred");
    return 0;
}

static int client(int server) {
    close(server);
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) return 21;
    struct sockaddr_un destination = { .sun_family = AF_UNIX };
    strcpy(destination.sun_path, alias);
    if (connect(fd, (struct sockaddr *)&destination, sizeof destination)) return 22;
    struct ucred owner;
    socklen_t n = sizeof owner;
    if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &owner, &n)) return 23;
    if (owner.pid != getppid() || owner.uid != getuid()) return 24;
    if (write(fd, "42", 2) != 2) return 25;
    close(fd);
    return 7;
}

/* Keep this usable with the compiler fixture's small musl header set. */
static long no_new_privs(void) {
    return syscall(SYS_prctl, 39L, 0L, 0L, 0L, 0L);
}

int main(void) {
    if (no_new_privs() != 0 || syscall(SYS_prctl, 38L, 1L, 0L, 0L, 0L)) return 51;
    if (syscall(SYS_prctl, 38L, 0L, 0L, 0L, 0L) != -1 || errno != EINVAL) return 52;
    if (no_new_privs() != 1) return 53;
    int proc = check_proc();
    if (proc) return proc;
    int file = open("/tmp/data", O_CREAT | O_RDWR, 0600);
    if (file < 0 || write(file, "abc", 3) != 3) return 1;
    if (ftruncate(file, 1) || truncate("/tmp/data", 3)) return 2;
    char data[3];
    if (pread(file, data, 3, 0) != 3 || memcmp(data, "a\0\0", 3)) return 3;
    if (lseek(file, 0, SEEK_CUR) != 3) return 4;
    close(file);
    puts("truncate and zero regrowth ok");

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    struct sockaddr_un local = { .sun_family = AF_UNIX };
    strcpy(local.sun_path, path);
    if (fd < 0 || bind(fd, (struct sockaddr *)&local, sizeof local)) return 5;
    if (listen(fd, 1) || symlink("orbita.sock", alias)) return 6;
    struct stat st;
    if (stat(alias, &st) || !S_ISSOCK(st.st_mode)) return 7;

    sigset_t wanted;
    sigemptyset(&wanted);
    sigaddset(&wanted, SIGCHLD);
    if (sigprocmask(SIG_BLOCK, &wanted, NULL)) return 8;
    pid_t pid = fork();
    if (pid < 0) return 9;
    if (!pid) {
        int inherited = no_new_privs() == 1;
        int outcome = client(fd);
        _exit(inherited ? outcome : 54);
    }
    int peer = accept4(fd, NULL, NULL, SOCK_CLOEXEC);
    if (peer < 0 || unlink(path) || unlink(alias)) return 10;
    struct ucred client_id;
    socklen_t len = sizeof client_id;
    if (getsockopt(peer, SOL_SOCKET, SO_PEERCRED, &client_id, &len)) return 11;
    if (client_id.pid != pid || client_id.uid != getuid()) return 12;
    if (read(peer, data, 2) != 2 || memcmp(data, "42", 2)) return 13;
    close(peer);
    close(fd);
    puts("Unix listener accepted child 42");

    siginfo_t info;
    struct timespec limit = {30, 0};
    if (sigtimedwait(&wanted, &info, &limit) != SIGCHLD) return 14;
    if (info.si_pid != pid || info.si_code != CLD_EXITED || info.si_status != 7) return 15;
    int status;
    if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status) || WEXITSTATUS(status) != 7) return 16;
    puts("SIGCHLD and waitpid status 7");
    if (no_new_privs() != 1) return 55;
    puts("no_new_privs inherited");
    return check_pi();
}
