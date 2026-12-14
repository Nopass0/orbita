/* Weak pipe readiness hooks for host units that link poll/select without
 * pipe.c. The guest links the strong implementations from pipe.c. */
#include <stdint.h>

__attribute__((weak)) int64_t orb_pipe_poll_fd(int fd) {
    (void)fd;
    return -1;
}

__attribute__((weak)) void orb_pipe_wait(void) {}
