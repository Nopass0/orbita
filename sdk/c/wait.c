/* POSIX wait/waitpid over the kernel child record table.
 *
 * Orbita child processes run synchronously inside spawn, so a successful
 * spawn has already stored its exit status before the parent resumes. */
#include <errno.h>
#include <sys/wait.h>

#include "orbita.h"

pid_t waitpid(pid_t pid, int *status, int options) {
    if ((options & ~(WNOHANG | WUNTRACED)) != 0) {
        errno = EINVAL;
        return -1;
    }
    const int nohang = (options & WNOHANG) != 0;
    uint32_t raw = 0;
    const int64_t result = orb_process_wait((int32_t)pid, nohang, &raw);
    if (result > 0) {
        if (status != NULL) *status = (int)raw;
        return (pid_t)result;
    }
    if (result == 0 && nohang) return 0;
    errno = result == -ORB_FS_NOT_FOUND ? ECHILD : EINVAL;
    return -1;
}

pid_t wait(int *status) {
    return waitpid(-1, status, 0);
}
