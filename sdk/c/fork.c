/* POSIX fork over the Orbita process scheduler ABI. */
#include <errno.h>
#include <sys/types.h>
#include <unistd.h>

#include "orbita.h"
#include "job.h"

pid_t fork(void) {
    const int64_t result = orb_process_fork();
    if (result < 0) {
        errno = result == -ORB_FS_UNSUPPORTED ? ENOSYS : EAGAIN;
        return -1;
    }
    if (!result) orb_signal_after_fork();
    return (pid_t)result;
}

static pid_t job_call(unsigned op, pid_t pid, pid_t group) {
    if (pid < 0 || group < 0) { errno = EINVAL; return -1; }
    const int64_t result = orb_process_control(op, pid, (uint32_t)group, 0, 0);
    if (result >= 0) return (pid_t)result;
    switch (-result) {
        case ORB_FS_NOT_FOUND: errno = ESRCH; break;
        case ORB_FS_PERMISSION_DENIED: errno = EPERM; break;
        case ORB_FS_BUSY: errno = EACCES; break;
        case ORB_FS_UNSUPPORTED: errno = ENOSYS; break;
        default: errno = EINVAL;
    }
    return -1;
}

pid_t getppid(void) { return job_call(JOB_PPID, 0, 0); }
pid_t getpgid(pid_t pid) { return job_call(JOB_PGID, pid, 0); }
pid_t getpgrp(void) { return getpgid(0); }
pid_t getsid(pid_t pid) { return job_call(JOB_SID, pid, 0); }
pid_t setsid(void) { return job_call(JOB_SETSID, 0, 0); }
int setpgid(pid_t pid, pid_t group) { return job_call(JOB_SETPGID, pid, group); }
int setpgrp(void) { return setpgid(0, 0); }
