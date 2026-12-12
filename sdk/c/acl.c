/* Access-ACL facade over the Orbita VFS. */
#include <sys/acl.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include "orbita.h"

static int status_errno(int64_t result) {
    switch (result) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_BUFFER_TOO_SMALL: return ERANGE;
        default: return EIO;
    }
}

acl_t acl_init(int count) {
    (void)count;
    acl_t acl = (acl_t)calloc(1, sizeof(struct orb_acl));
    if (acl == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    acl->capacity = 64;
    return acl;
}

int acl_create_entry(acl_t *acl, acl_entry_t *entry) {
    if (acl == NULL || *acl == NULL || entry == NULL) {
        errno = EINVAL;
        return -1;
    }
    if ((*acl)->count >= (*acl)->capacity) {
        errno = ENOSPC;
        return -1;
    }
    *entry = &(*acl)->entries[(*acl)->count++];
    memset(*entry, 0, sizeof **entry);
    return 0;
}

int acl_get_entry(acl_t acl, int entry_id, acl_entry_t *entry) {
    if (acl == NULL || entry == NULL
        || (entry_id != ACL_FIRST_ENTRY && entry_id != ACL_NEXT_ENTRY)) {
        errno = EINVAL;
        return -1;
    }
    if (entry_id == ACL_FIRST_ENTRY) acl->cursor = 0;
    else ++acl->cursor;
    if (acl->cursor >= acl->count) return 0;
    *entry = &acl->entries[acl->cursor];
    return 1;
}

int acl_get_tag_type(acl_entry_t entry, acl_tag_t *tag) {
    if (entry == NULL || tag == NULL) {
        errno = EINVAL;
        return -1;
    }
    *tag = entry->tag;
    return 0;
}

int acl_set_tag_type(acl_entry_t entry, acl_tag_t tag) {
    if (entry == NULL) {
        errno = EINVAL;
        return -1;
    }
    entry->tag = tag;
    return 0;
}

int acl_get_qualifier(acl_entry_t entry, void **qualifier) {
    if (entry == NULL || qualifier == NULL) {
        errno = EINVAL;
        return -1;
    }
    uint32_t *id = (uint32_t *)malloc(sizeof *id);
    if (id == NULL) {
        errno = ENOMEM;
        return -1;
    }
    *id = entry->id;
    *qualifier = id;
    return 0;
}

int acl_set_qualifier(acl_entry_t entry, const void *qualifier) {
    if (entry == NULL || qualifier == NULL) {
        errno = EINVAL;
        return -1;
    }
    entry->id = *(const uint32_t *)qualifier;
    return 0;
}

int acl_get_permset(acl_entry_t entry, acl_permset_t *permset) {
    if (entry == NULL || permset == NULL) {
        errno = EINVAL;
        return -1;
    }
    *permset = &entry->permset;
    return 0;
}

int acl_set_permset(acl_entry_t entry, acl_permset_t permset) {
    if (entry == NULL || permset == NULL) {
        errno = EINVAL;
        return -1;
    }
    entry->permset.bits = permset->bits;
    return 0;
}

int acl_add_perm(acl_permset_t permset, acl_perm_t perm) {
    if (permset == NULL) {
        errno = EINVAL;
        return -1;
    }
    permset->bits |= perm & 7u;
    return 0;
}

int acl_clear_perms(acl_permset_t permset) {
    if (permset == NULL) {
        errno = EINVAL;
        return -1;
    }
    permset->bits = 0;
    return 0;
}

int acl_free(void *object) {
    free(object);
    return 0;
}

acl_t acl_get_file(const char *path, acl_type_t type) {
    if (path == NULL || (type != ACL_TYPE_ACCESS && type != ACL_TYPE_DEFAULT)) {
        errno = EINVAL;
        return NULL;
    }
    const int64_t count = type == ACL_TYPE_DEFAULT
        ? orb_acl_get_default(path, NULL, 0)
        : orb_acl_get(path, NULL, 0);
    if (count < 0) {
        errno = status_errno(count);
        return NULL;
    }
    acl_t acl = acl_init((int)count);
    if (acl == NULL) return NULL;
    if (count == 0) return acl;
    if (count > 64) {
        acl_free(acl);
        errno = ERANGE;
        return NULL;
    }
    unsigned char raw[64 * 8];
    const int64_t loaded = type == ACL_TYPE_DEFAULT
        ? orb_acl_get_default(path, raw, (size_t)count)
        : orb_acl_get(path, raw, (size_t)count);
    if (loaded < 0) {
        const int saved = status_errno(loaded);
        acl_free(acl);
        errno = saved;
        return NULL;
    }
    for (int i = 0; i < (int)loaded; ++i) {
        struct orb_acl_entry *entry = &acl->entries[i];
        entry->tag = (acl_tag_t)(raw[i * 8] | ((acl_tag_t)raw[i * 8 + 1] << 8));
        entry->permset.bits = raw[i * 8 + 2] & 7u;
        entry->id = (uint32_t)raw[i * 8 + 4]
            | ((uint32_t)raw[i * 8 + 5] << 8)
            | ((uint32_t)raw[i * 8 + 6] << 16)
            | ((uint32_t)raw[i * 8 + 7] << 24);
    }
    acl->count = (int)loaded;
    return acl;
}

int acl_set_file(const char *path, acl_type_t type, acl_t acl) {
    if (path == NULL || acl == NULL
        || (type != ACL_TYPE_ACCESS && type != ACL_TYPE_DEFAULT)) {
        errno = EINVAL;
        return -1;
    }
    if (acl->count < 0 || acl->count > 64) {
        errno = EINVAL;
        return -1;
    }
    unsigned char raw[64 * 8];
    for (int i = 0; i < acl->count; ++i) {
        const struct orb_acl_entry *entry = &acl->entries[i];
        raw[i * 8] = (unsigned char)entry->tag;
        raw[i * 8 + 1] = (unsigned char)(entry->tag >> 8);
        raw[i * 8 + 2] = (unsigned char)(entry->permset.bits & 7u);
        raw[i * 8 + 3] = 0;
        raw[i * 8 + 4] = (unsigned char)entry->id;
        raw[i * 8 + 5] = (unsigned char)(entry->id >> 8);
        raw[i * 8 + 6] = (unsigned char)(entry->id >> 16);
        raw[i * 8 + 7] = (unsigned char)(entry->id >> 24);
    }
    const int64_t result = type == ACL_TYPE_DEFAULT
        ? orb_acl_set_default(path, raw, (size_t)acl->count)
        : orb_acl_set(path, raw, (size_t)acl->count);
    if (result < 0) {
        errno = status_errno(result);
        return -1;
    }
    return 0;
}
