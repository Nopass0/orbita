/* POSIX fork over the Orbita cooperative scheduler ABI. */
#include <errno.h>
#include <sys/types.h>
#include <unistd.h>

#include "orbita.h"

pid_t fork(void) {
    const int64_t result = orb_process_fork();
    if (result < 0) {
        errno = result == -ORB_FS_UNSUPPORTED ? ENOSYS : EAGAIN;
        return -1;
    }
    return (pid_t)result;
}
