/* libcap-shaped file/process capability facade over the Orbita VFS. */
#include <sys/capability.h>
#include <errno.h>
#include <stdlib.h>
#include "orbita.h"

static int operation_errno(int64_t result) {
    switch (result) {
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_PERMISSION_DENIED: return EPERM;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        default: return EIO;
    }
}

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

static int valid_capability(cap_value_t capability) {
    return capability >= 0 && capability <= 63;
}

int cap_get_bound(cap_value_t capability) {
    if (!valid_capability(capability)) {
        errno = EINVAL;
        return -1;
    }
    uint64_t bits = 0;
    const int64_t result = orb_cap_get_bounding(&bits);
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    return (int)((bits >> capability) & 1u);
}

int cap_drop_bound(cap_value_t capability) {
    if (!valid_capability(capability)) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_cap_drop_bounding(capability);
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    return 0;
}

int cap_get_ambient(cap_value_t capability) {
    if (!valid_capability(capability)) {
        errno = EINVAL;
        return -1;
    }
    uint64_t bits = 0;
    const int64_t result = orb_cap_get_ambient(&bits);
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    return (int)((bits >> capability) & 1u);
}

int cap_set_ambient(cap_value_t capability, cap_flag_value_t value) {
    if (!valid_capability(capability) || (value != CAP_SET && value != CAP_CLEAR)) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = value == CAP_SET
        ? orb_cap_ambient_raise(capability)
        : orb_cap_ambient_lower(capability);
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    return 0;
}

int cap_reset_ambient(void) {
    const int64_t result = orb_cap_ambient_clear();
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    return 0;
}

static int check_header(struct __user_cap_header_struct *header) {
    if (header == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (header->version != _LINUX_CAPABILITY_VERSION_3) {
        header->version = _LINUX_CAPABILITY_VERSION_3;
        errno = EINVAL;
        return -1;
    }
    if (header->pid != 0 && header->pid != (int)orb_process_id()) {
        errno = ESRCH;
        return -1;
    }
    return 0;
}

int capget(struct __user_cap_header_struct *header,
           struct __user_cap_data_struct *data) {
    if (data == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (check_header(header) != 0) return -1;
    struct orb_cap_sets sets;
    const int64_t result = orb_cap_get_proc_sets(&sets);
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    data[0].effective = (uint32_t)sets.effective;
    data[0].permitted = (uint32_t)sets.permitted;
    data[0].inheritable = (uint32_t)sets.inheritable;
    data[1].effective = (uint32_t)(sets.effective >> 32);
    data[1].permitted = (uint32_t)(sets.permitted >> 32);
    data[1].inheritable = (uint32_t)(sets.inheritable >> 32);
    return 0;
}

int capset(struct __user_cap_header_struct *header,
           const struct __user_cap_data_struct *data) {
    if (data == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (check_header(header) != 0) return -1;
    struct orb_cap_sets sets = {
        .permitted = (uint64_t)data[0].permitted | ((uint64_t)data[1].permitted << 32),
        .effective = (uint64_t)data[0].effective | ((uint64_t)data[1].effective << 32),
        .inheritable = (uint64_t)data[0].inheritable | ((uint64_t)data[1].inheritable << 32),
    };
    const int64_t result = orb_cap_set_proc_sets(&sets);
    if (result < 0) {
        errno = operation_errno(result);
        return -1;
    }
    return 0;
}
