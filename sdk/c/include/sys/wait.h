#ifndef ORBITA_SYS_WAIT_H
#define ORBITA_SYS_WAIT_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define WNOHANG 1
#define WUNTRACED 2
#define WCONTINUED 8

#define WIFEXITED(status) (((status) & 0x7f) == 0)
#define WEXITSTATUS(status) (((status) >> 8) & 0xff)
/* Low seven bits 0 and 127 are reserved for exit and state changes. */
#define WIFSIGNALED(status) ((unsigned)(((status) & 0x7f) - 1) < 126u)
#define WIFCONTINUED(status) ((status) == 0xffff)
#define WTERMSIG(status) ((status) & 0x7f)
#define WIFSTOPPED(status) (((status) & 0xff) == 0x7f)
#define WSTOPSIG(status) (((status) >> 8) & 0xff)

/* Positive PID selects one child, -1 any, zero the current group, and
 * values below -1 the specified group. WNOHANG returns 0 for a live match.
 * WUNTRACED and WCONTINUED report state changes without reaping the child. */
pid_t waitpid(pid_t pid, int *status, int options);
pid_t wait(int *status);

#ifdef __cplusplus
}
#endif

#endif
