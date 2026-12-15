/* Host check of wait/waitpid status and error handling. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <signal.h>
#include <sys/wait.h>

#include "orbita.h"

int64_t orb_process_wait(int32_t pid, int options, uint32_t *status) {
    const int nohang = options & WNOHANG;
    if (pid == -44 && options == (WUNTRACED | WNOHANG)) {
        *status = (SIGSTOP << 8) | 0x7f;
        return 45;
    }
    if (pid == 45 && options == WCONTINUED) {
        *status = 0xffff;
        return 45;
    }
    if (pid == 77) {
        *status = (uint32_t)(42 << 8);
        return 77;
    }
    if (pid == 88) return 0;
    if (pid == -1 && !nohang) {
        *status = (uint32_t)(9 << 8);
        return 99;
    }
    if (nohang) return 0;
    return -ORB_FS_NOT_FOUND;
}

int main(void) {
    int status = 0;
    assert(waitpid(77, &status, 0) == 77);
    assert(WIFEXITED(status) && WEXITSTATUS(status) == 42);
    assert(waitpid(88, &status, WNOHANG) == 0);
    assert(waitpid(-44, &status, WNOHANG | WUNTRACED) == 45);
    assert(WIFSTOPPED(status) && WSTOPSIG(status) == SIGSTOP);
    assert(!WIFSIGNALED(status) && !WIFEXITED(status) && !WIFCONTINUED(status));
    assert(waitpid(45, &status, WCONTINUED) == 45);
    assert(WIFCONTINUED(status) && !WIFSTOPPED(status));
    assert(!WIFSIGNALED(status) && !WIFEXITED(status));
    assert(WIFSIGNALED(SIGKILL) && WTERMSIG(SIGKILL) == SIGKILL);
    assert(wait(&status) == 99);
    assert(WIFEXITED(status) && WEXITSTATUS(status) == 9);
    errno = 0;
    assert(waitpid(1234, &status, 0) == -1 && errno == ECHILD);
    errno = 0;
    assert(waitpid(77, &status, 0x8000) == -1 && errno == EINVAL);
    return 0;
}
