/* POSIX configuration queries for the Orbita SDK. */
#include <errno.h>
#include <unistd.h>

#include "orbita.h"

#define PAGE_SIZE 4096

long sysconf(int name) {
    switch (name) {
        case _SC_ARG_MAX: return 32768;
        case _SC_CHILD_MAX: return 1;
        case _SC_CLK_TCK: return 1000;
        case _SC_NGROUPS_MAX: return 0;
        case _SC_OPEN_MAX: return 16;
        case _SC_STREAM_MAX: return 16;
        case _SC_TZNAME_MAX: return 0;
        case _SC_JOB_CONTROL: return -1;
        case _SC_SAVED_IDS: return 1;
        case _SC_VERSION: return 200809L;
        case _SC_PAGESIZE:
#if defined(_SC_PAGE_SIZE) && _SC_PAGE_SIZE != _SC_PAGESIZE
        case _SC_PAGE_SIZE:
#endif
            return PAGE_SIZE;
        case _SC_NPROCESSORS_ONLN: {
            const int64_t count = orb_cpu_count();
            return count >= 1 ? (long)count : 1;
        }
        case _SC_PHYS_PAGES:
        case _SC_AVPHYS_PAGES:
            return -1;
        default:
            errno = EINVAL;
            return -1;
    }
}

int getpagesize(void) {
    return PAGE_SIZE;
}

long pathconf(const char *path, int name) {
    (void)path;
    switch (name) {
        case _PC_LINK_MAX: return 1;
        case _PC_MAX_CANON: return 255;
        case _PC_MAX_INPUT: return 255;
        case _PC_NAME_MAX: return 255;
        case _PC_PATH_MAX: return 4096;
        case _PC_PIPE_BUF: return 4096;
        case _PC_CHOWN_RESTRICTED: return 1;
        case _PC_NO_TRUNC: return 0;
        case _PC_VDISABLE: return 0;
        default:
            errno = EINVAL;
            return -1;
    }
}

long fpathconf(int descriptor, int name) {
    (void)descriptor;
    return pathconf(NULL, name);
}
