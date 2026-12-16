/* prctl subset: bounding and ambient capability queries/mutations. */
#include <sys/prctl.h>
#include <errno.h>
#include <stdarg.h>
#include <stdint.h>

#include "orbita.h"

static int prctl_errno(int64_t result) {
    switch (result) {
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_PERMISSION_DENIED: return EPERM;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        default: return EIO;
    }
}

static int valid_capability(int capability) {
    return capability >= 0 && capability <= 63;
}

int prctl(int option, ...) {
    va_list arguments;
    va_start(arguments, option);
    if (option == PR_CAPBSET_READ) {
        const int capability = va_arg(arguments, int);
        va_end(arguments);
        if (!valid_capability(capability)) {
            errno = EINVAL;
            return -1;
        }
        uint64_t bits = 0;
        const int64_t result = orb_cap_get_bounding(&bits);
        if (result < 0) {
            errno = prctl_errno(result);
            return -1;
        }
        return (int)((bits >> capability) & 1u);
    }
    if (option == PR_CAPBSET_DROP) {
        const int capability = va_arg(arguments, int);
        va_end(arguments);
        if (!valid_capability(capability)) {
            errno = EINVAL;
            return -1;
        }
        const int64_t result = orb_cap_drop_bounding(capability);
        if (result < 0) {
            errno = prctl_errno(result);
            return -1;
        }
        return 0;
    }
    if (option == PR_CAP_AMBIENT) {
        const int subcommand = va_arg(arguments, int);
        const int argument = va_arg(arguments, int);
        va_end(arguments);
        if (subcommand == PR_CAP_AMBIENT_IS_SET) {
            if (!valid_capability(argument)) {
                errno = EINVAL;
                return -1;
            }
            uint64_t bits = 0;
            const int64_t result = orb_cap_get_ambient(&bits);
            if (result < 0) {
                errno = prctl_errno(result);
                return -1;
            }
            return (int)((bits >> argument) & 1u);
        }
        if (subcommand == PR_CAP_AMBIENT_RAISE || subcommand == PR_CAP_AMBIENT_LOWER) {
            if (!valid_capability(argument)) {
                errno = EINVAL;
                return -1;
            }
            const int64_t result = subcommand == PR_CAP_AMBIENT_RAISE
                ? orb_cap_ambient_raise(argument)
                : orb_cap_ambient_lower(argument);
            if (result < 0) {
                errno = prctl_errno(result);
                return -1;
            }
            return 0;
        }
        if (subcommand == PR_CAP_AMBIENT_CLEAR_ALL) {
            if (argument != 0) {
                errno = EINVAL;
                return -1;
            }
            const int64_t result = orb_cap_ambient_clear();
            if (result < 0) {
                errno = prctl_errno(result);
                return -1;
            }
            return 0;
        }
        errno = EINVAL;
        return -1;
    }
    va_end(arguments);
    errno = EINVAL;
    return -1;
}
