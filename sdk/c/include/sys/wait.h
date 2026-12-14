#ifndef ORBITA_SYS_WAIT_H
#define ORBITA_SYS_WAIT_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define WNOHANG 1
#define WUNTRACED 2

#define WIFEXITED(status) (((status) & 0x7f) == 0)
#define WEXITSTATUS(status) (((status) >> 8) & 0xff)
#define WIFSIGNALED(status) ((((status) & 0x7f) + 1) >= 2)
#define WTERMSIG(status) ((status) & 0x7f)
#define WIFSTOPPED(status) (((status) & 0xff) == 0x7f)
#define WSTOPSIG(status) (((status) >> 8) & 0xff)

/* Reap a child that has already finished. Children run synchronously, so a
 * successful spawn has already completed when the parent resumes; waitpid
 * reports its stored status. pid -1 waits for any child, pid > 0 for that
 * child. WNOHANG returns 0 when no matching child exists. Returns the pid,
 * 0 for WNOHANG, or -1 with ECHILD/EINVAL. */
pid_t waitpid(pid_t pid, int *status, int options);
pid_t wait(int *status);

#ifdef __cplusplus
}
#endif

#endif
