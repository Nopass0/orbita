/* Run the same dynamic PIE on both kernels. posix_spawn must report a
 * failed exec synchronously. A successful exec must detach the image. */
#define _GNU_SOURCE
#include <errno.h>
#include <sched.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

static int collect(pid_t child, int expected) {
    int status;
    return waitpid(child, &status, 0) == child && WIFEXITED(status)
           && WEXITSTATUS(status) == expected;
}

static int update(void *address) {
    *(volatile int *)address = 42;
    return 17;
}

int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "child")) {
        return 23;
    }
    pid_t pid = -1;
    char *args[] = { "orb-spawn", "child", NULL };
    char *env[] = { "LANG=C", NULL };
    int error = posix_spawn(&pid, "/no-such-orbita-program", NULL, NULL, args, env);
    if (error != ENOENT) {
        printf("missing program returned %d, expected ENOENT\n", error);
        return 1;
    }
    int status;
    if (waitpid(-1, &status, WNOHANG) != -1 || errno != ECHILD) {
        puts("unexpected child after missing program");
        return 2;
    }
    static _Alignas(16) unsigned char stack[65536];
    static volatile int cell;
    for (int shared = 0; shared < 2; ++shared) {
        int flags = SIGCHLD | CLONE_VFORK | (shared ? CLONE_VM : 0);
        pid = clone(update, stack + sizeof(stack), flags, (void *)&cell);
        if (pid < 0 || !collect(pid, 17) || cell != (shared ? 42 : 0)) {
            printf("memory after clone shared=%d value=%d\n", shared, cell);
            return 3;
        }
    }
    error = posix_spawn(&pid, "/proc/self/exe", NULL, NULL, args, env);
    if (error || !collect(pid, 23) || cell != 42) {
        printf("self exec returned %d, parent value=%d\n", error, cell);
        return 4;
    }
    puts("spawn ENOENT reaped private shared exec verified");
    return 0;
}
