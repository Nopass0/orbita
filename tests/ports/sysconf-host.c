/* Host check of sysconf/pathconf/getpagesize constants. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <unistd.h>

int64_t orb_cpu_count(void) { return 3; }

int main(void) {
    assert(sysconf(_SC_PAGESIZE) == 4096);
    assert(sysconf(_SC_PAGE_SIZE) == 4096);
    assert(sysconf(_SC_NPROCESSORS_ONLN) == 3);
    assert(sysconf(_SC_OPEN_MAX) == 16);
    assert(sysconf(_SC_STREAM_MAX) == 16);
    assert(sysconf(_SC_CLK_TCK) == 1000);
    assert(sysconf(_SC_ARG_MAX) == 32768);
    assert(sysconf(_SC_VERSION) == 200809L);
    assert(getpagesize() == 4096);
    assert(pathconf("/", _PC_PATH_MAX) == 4096);
    assert(pathconf("/", _PC_NAME_MAX) == 255);
    assert(fpathconf(0, _PC_NAME_MAX) == 255);
    assert(fpathconf(0, _PC_CHOWN_RESTRICTED) == 1);
    errno = 0;
    assert(sysconf(9999) == -1 && errno == EINVAL);
    errno = 0;
    assert(pathconf(0, 9999) == -1 && errno == EINVAL);
    return 0;
}
