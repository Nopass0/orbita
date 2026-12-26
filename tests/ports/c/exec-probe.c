/* POSIX fork + execve probe: the child replaces its image with wait-child
 * (which exits 42) and the parent reaps status 42 from the same pid. */
#include <stdio.h>
#include <fcntl.h>
#include <orbita.h>
#define KEEP "/apps/wait-child.orbpkg"
#define DROP "/apps/exec-probe.orbpkg"
#include <sys/wait.h>
#include <unistd.h>

int orb_app_main(void)
{
    int fd = open(KEEP, O_RDONLY | O_CLOEXEC);
    int other = open(DROP, O_RDONLY);
    int ends[2];
    if (fd < 0 || other < 0 || pipe2(ends, O_CLOEXEC) != 0) return 193;
    if (write(ends[1], "P", 1) != 1) return 194;
    const pid_t child = fork();
    if (child < 0) return 190;
    if (child == 0) {
        char *const argv[] = {"wait-child", NULL};
        int dupfd = fcntl(other, F_DUPFD_CLOEXEC, 0);
        if (dupfd < 0 || fcntl(fd, F_SETFD, 0) ||
            fcntl(other, F_SETFD, FD_CLOEXEC) || fcntl(ends[0], F_SETFD, 0)) _exit(34);
        if (orb_std_lock(KEEP, sizeof KEEP - 1, 1) ||
            orb_std_lock(DROP, sizeof DROP - 1, 1)) _exit(35);
        char a[32], b[32], c[32], d[32], e[32];
        snprintf(a, sizeof a, "KEEP=%d", fd);
        snprintf(b, sizeof b, "DROP=%d", other);
        snprintf(c, sizeof c, "DUP=%d", dupfd);
        snprintf(d, sizeof d, "READER=%d", ends[0]);
        snprintf(e, sizeof e, "WRITER=%d", ends[1]);
        char *const envp[] = {"PWD=/", a, b, c, d, e, NULL};
        if (execve("/apps/absent.orbpkg", argv, envp) != -1 ||
            fcntl(other, F_GETFD) != FD_CLOEXEC) _exit(36);
        execve("/apps/wait-child.orbpkg", argv, envp);
        _exit(33);
    }
    int status = 0;
    if (waitpid(child, &status, 0) != child) return 191;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 42) return 192;
    char value;
    if (fcntl(fd, F_GETFD) != FD_CLOEXEC || fcntl(other, F_GETFD) != 0 ||
        read(fd, &value, 1) != 1 || value != 'R' ||
        orb_std_lock(KEEP, sizeof KEEP - 1, 1)) return 195;
    close(fd); close(other); close(ends[0]); close(ends[1]);
    printf("exec-probe: FD_CLOEXEC shared offset pipe locks ok\n");
    printf("exec-probe: child=%d status=%d\n", (int)child, WEXITSTATUS(status));
    return 0;
}
