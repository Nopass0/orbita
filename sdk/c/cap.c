/* Minimal file-capability facade over the Orbita VFS. */
#include <sys/capability.h>
#include <errno.h>
#include <stdlib.h>
#include "orbita.h"

static int status_errno(int64_t result) {
    switch (result) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        default: return EIO;
    }
}

cap_t cap_get_file(const char *path) {
    if (path == NULL) {
        errno = EINVAL;
        return NULL;
    }
    cap_t capabilities = (cap_t)calloc(1, sizeof(struct orb_cap));
    if (capabilities == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    uint64_t bits = 0;
    const int64_t result = orb_cap_get(path, &bits);
    if (result < 0) {
        const int saved = status_errno(result);
        free(capabilities);
        errno = saved;
        return NULL;
    }
    capabilities->bits = bits;
    return capabilities;
}

int cap_set_file(const char *path, cap_t capabilities) {
    if (path == NULL || capabilities == NULL) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_cap_set(path, capabilities->bits);
    if (result < 0) {
        errno = status_errno(result);
        return -1;
    }
    return 0;
}

cap_t cap_get_proc(void) {
    cap_t capabilities = (cap_t)calloc(1, sizeof(struct orb_cap));
    if (capabilities == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    uint64_t bits = 0;
    const int64_t result = orb_cap_get_proc(&bits);
    if (result < 0) {
        const int saved = status_errno(result);
        free(capabilities);
        errno = saved;
        return NULL;
    }
    capabilities->bits = bits;
    return capabilities;
}

int cap_set_proc(cap_t capabilities) {
    if (capabilities == NULL) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_cap_set_proc(capabilities->bits);
    if (result < 0) {
        errno = status_errno(result);
        return -1;
    }
    return 0;
}

int cap_get_flag(cap_t capabilities, cap_value_t capability,
                 cap_flag_t flag, cap_flag_value_t *value) {
    if (capabilities == NULL || value == NULL || capability < 0 || capability > 63
        || (flag != CAP_EFFECTIVE && flag != CAP_PERMITTED
            && flag != CAP_INHERITABLE)) {
        errno = EINVAL;
        return -1;
    }
    *value = (capabilities->bits >> capability) & 1u ? CAP_SET : CAP_CLEAR;
    return 0;
}

int cap_set_flag(cap_t capabilities, cap_flag_t flag, int count,
                 const cap_value_t *capabilities_list,
                 cap_flag_value_t value) {
    if (capabilities == NULL || count < 0
        || (count != 0 && capabilities_list == NULL)
        || (flag != CAP_EFFECTIVE && flag != CAP_PERMITTED
            && flag != CAP_INHERITABLE)
        || (value != CAP_SET && value != CAP_CLEAR)) {
        errno = EINVAL;
        return -1;
    }
    for (int i = 0; i < count; ++i) {
        const int capability = capabilities_list[i];
        if (capability < 0 || capability > 63) {
            errno = EINVAL;
            return -1;
        }
        if (value == CAP_SET) capabilities->bits |= UINT64_C(1) << capability;
        else capabilities->bits &= ~(UINT64_C(1) << capability);
    }
    return 0;
}

int cap_clear(cap_t capabilities) {
    if (capabilities == NULL) {
        errno = EINVAL;
        return -1;
    }
    capabilities->bits = 0;
    return 0;
}

void *cap_free(void *object) {
    free(object);
    return NULL;
}
