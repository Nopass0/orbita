/* Wait for a fork child or collect a synchronous spawn status. */
extern void orb_signal_poll(void) __attribute__((weak));
extern void orb_signal_reset_interrupt(void) __attribute__((weak));
extern int orb_signal_take_interrupt(void) __attribute__((weak));
#include <errno.h>
#include <sys/wait.h>

#include "orbita.h"

pid_t waitpid(pid_t pid, int *status, int options) {
    if ((options & ~(WNOHANG | WUNTRACED | WCONTINUED)) != 0) {
        errno = EINVAL;
        return -1;
    }
    const int nohang = (options & WNOHANG) != 0;
    uint32_t raw = 0;
    int64_t result;
    if (orb_signal_reset_interrupt) orb_signal_reset_interrupt();
    for (;;) {
        result = orb_process_wait((int32_t)pid, options, &raw);
        if (orb_signal_poll) orb_signal_poll();
        if (result == -ORB_FS_INTERRUPTED && !nohang) {
            const int state = orb_signal_take_interrupt ? orb_signal_take_interrupt() : 1;
            if (state == 2) continue;
            errno = EINTR;
            return -1;
        }
        if (result == -ORB_FS_BUSY && !nohang) {
            if (orb_signal_take_interrupt && orb_signal_take_interrupt() == 1) {
                errno = EINTR;
                return -1;
            }
            continue;
        }
        break;
    }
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
