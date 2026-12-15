/* POSIX fork + execve probe: the child replaces its image with wait-child
 * (which exits 42) and the parent reaps status 42 from the same pid. */
#include <stdio.h>
#include <sys/wait.h>
#include <unistd.h>

int orb_app_main(void)
{
    const pid_t child = fork();
    if (child < 0) return 190;
    if (child == 0) {
        char *const argv[] = {"wait-child", NULL};
        char *const envp[] = {"PWD=/", NULL};
        execve("/apps/wait-child.orbpkg", argv, envp);
        _exit(33);
    }
    int status = 0;
    if (waitpid(child, &status, 0) != child) return 191;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 42) return 192;
    printf("exec-probe: child=%d status=%d\n", (int)child, WEXITSTATUS(status));
    return 0;
}
