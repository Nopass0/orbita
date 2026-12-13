/* libcap-shaped file/process capability facade over the Orbita VFS. */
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

static void copy_sets(struct orb_cap *target, const struct orb_cap_sets *source) {
    target->permitted = source->permitted;
    target->effective = source->effective;
    target->inheritable = source->inheritable;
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
    struct orb_cap_sets sets;
    const int64_t result = orb_cap_get_sets(path, &sets);
    if (result < 0) {
        const int saved = status_errno(result);
        free(capabilities);
        errno = saved;
        return NULL;
    }
    copy_sets(capabilities, &sets);
    return capabilities;
}

int cap_set_file(const char *path, cap_t capabilities) {
    if (path == NULL || capabilities == NULL) {
        errno = EINVAL;
        return -1;
    }
    const struct orb_cap_sets sets = {
        .permitted = capabilities->permitted,
        .effective = capabilities->effective,
        .inheritable = capabilities->inheritable,
    };
    const int64_t result = orb_cap_set_sets(path, &sets);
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
    struct orb_cap_sets sets;
    const int64_t result = orb_cap_get_proc_sets(&sets);
    if (result < 0) {
        const int saved = status_errno(result);
        free(capabilities);
        errno = saved;
        return NULL;
    }
    copy_sets(capabilities, &sets);
    return capabilities;
}

int cap_set_proc(cap_t capabilities) {
    if (capabilities == NULL) {
        errno = EINVAL;
        return -1;
    }
    const struct orb_cap_sets sets = {
        .permitted = capabilities->permitted,
        .effective = capabilities->effective,
        .inheritable = capabilities->inheritable,
    };
    const int64_t result = orb_cap_set_proc_sets(&sets);
    if (result < 0) {
        errno = status_errno(result);
        return -1;
    }
    return 0;
}

static uint64_t *flag_bits(cap_t capabilities, cap_flag_t flag) {
    if (flag == CAP_EFFECTIVE) return &capabilities->effective;
    if (flag == CAP_PERMITTED) return &capabilities->permitted;
    if (flag == CAP_INHERITABLE) return &capabilities->inheritable;
    return NULL;
}

int cap_get_flag(cap_t capabilities, cap_value_t capability,
                 cap_flag_t flag, cap_flag_value_t *value) {
    if (capabilities == NULL || value == NULL || capability < 0 || capability > 63) {
        errno = EINVAL;
        return -1;
    }
    const uint64_t *bits = flag_bits(capabilities, flag);
    if (bits == NULL) {
        errno = EINVAL;
        return -1;
    }
    *value = ((*bits >> capability) & 1u) ? CAP_SET : CAP_CLEAR;
    return 0;
}

int cap_set_flag(cap_t capabilities, cap_flag_t flag, int count,
                 const cap_value_t *capabilities_list,
                 cap_flag_value_t value) {
    if (capabilities == NULL || count < 0
        || (count != 0 && capabilities_list == NULL)
        || (value != CAP_SET && value != CAP_CLEAR)) {
        errno = EINVAL;
        return -1;
    }
    uint64_t *bits = flag_bits(capabilities, flag);
    if (bits == NULL) {
        errno = EINVAL;
        return -1;
    }
    for (int i = 0; i < count; ++i) {
        const int capability = capabilities_list[i];
        if (capability < 0 || capability > 63) {
            errno = EINVAL;
            return -1;
        }
        if (value == CAP_SET) *bits |= UINT64_C(1) << capability;
        else *bits &= ~(UINT64_C(1) << capability);
    }
    return 0;
}

int cap_clear(cap_t capabilities) {
    if (capabilities == NULL) {
        errno = EINVAL;
        return -1;
    }
    capabilities->permitted = 0;
    capabilities->effective = 0;
    capabilities->inheritable = 0;
    return 0;
}

void *cap_free(void *object) {
    free(object);
    return NULL;
}
