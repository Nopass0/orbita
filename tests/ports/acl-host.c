/* Host-side check of the C ACL facade over mocked orb_acl_* calls. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>

#include "orbita.h"
#include <sys/acl.h>

static unsigned char stored[64 * 8];
static unsigned char stored_default[64 * 8];
static int stored_count;
static int stored_default_count;
static int store_error;

static int host_errno;
int *orb_errno_location(void) { return &host_errno; }

int64_t orb_acl_get(const char *path, void *buffer, size_t capacity) {
    assert(strcmp(path, "/acl-target") == 0);
    if (store_error) return store_error;
    if (buffer == NULL || capacity == 0) return stored_count;
    if (capacity < (size_t)stored_count) return -ORB_FS_BUFFER_TOO_SMALL;
    memcpy(buffer, stored, (size_t)stored_count * 8);
    return stored_count;
}

int64_t orb_acl_set(const char *path, const void *entries, size_t count) {
    assert(strcmp(path, "/acl-target") == 0);
    if (store_error) return store_error;
    if (count > 64) return -ORB_FS_INVALID_ARGUMENT;
    memcpy(stored, entries, count * 8);
    stored_count = (int)count;
    return 0;
}

int64_t orb_acl_get_default(const char *path, void *buffer, size_t capacity) {
    assert(strcmp(path, "/acl-dir") == 0);
    if (store_error) return store_error;
    if (buffer == NULL || capacity == 0) return stored_default_count;
    if (capacity < (size_t)stored_default_count) return -ORB_FS_BUFFER_TOO_SMALL;
    memcpy(buffer, stored_default, (size_t)stored_default_count * 8);
    return stored_default_count;
}

int64_t orb_acl_set_default(const char *path, const void *entries, size_t count) {
    assert(strcmp(path, "/acl-dir") == 0);
    if (store_error) return store_error;
    if (count > 64) return -ORB_FS_INVALID_ARGUMENT;
    memcpy(stored_default, entries, count * 8);
    stored_default_count = (int)count;
    return 0;
}

static void add_entry(acl_t acl, acl_tag_t tag, uint32_t id, uint32_t bits) {
    acl_entry_t entry;
    acl_permset_t permset;
    assert(acl_create_entry(&acl, &entry) == 0);
    assert(acl_set_tag_type(entry, tag) == 0);
    if (id != 0) assert(acl_set_qualifier(entry, &id) == 0);
    assert(acl_get_permset(entry, &permset) == 0);
    assert(acl_clear_perms(permset) == 0);
    if (bits & ACL_READ) assert(acl_add_perm(permset, ACL_READ) == 0);
    if (bits & ACL_WRITE) assert(acl_add_perm(permset, ACL_WRITE) == 0);
    if (bits & ACL_EXECUTE) assert(acl_add_perm(permset, ACL_EXECUTE) == 0);
}

int main(void) {
    acl_t acl = acl_init(5);
    assert(acl != NULL);
    add_entry(acl, ACL_USER_OBJ, 0, ACL_READ | ACL_WRITE);
    add_entry(acl, ACL_USER, 1234, ACL_READ);
    add_entry(acl, ACL_GROUP_OBJ, 0, 0);
    add_entry(acl, ACL_MASK, 0, ACL_READ);
    add_entry(acl, ACL_OTHER, 0, 0);
    assert(acl_set_file("/acl-target", ACL_TYPE_ACCESS, acl) == 0);
    assert(acl_free(acl) == 0);
    assert(stored_count == 5);
    assert(stored[0] == ACL_USER_OBJ && stored[2] == (ACL_READ | ACL_WRITE));
    assert(stored[8] == ACL_USER && stored[12] == 0xd2 && stored[13] == 0x04);

    acl = acl_get_file("/acl-target", ACL_TYPE_ACCESS);
    assert(acl != NULL);
    acl_entry_t entry;
    int count = 0;
    acl_tag_t tag = 0;
    void *qualifier = NULL;
    acl_permset_t permset = NULL;
    while (acl_get_entry(acl, count == 0 ? ACL_FIRST_ENTRY : ACL_NEXT_ENTRY,
                         &entry) == 1) {
        assert(acl_get_tag_type(entry, &tag) == 0);
        assert(acl_get_permset(entry, &permset) == 0);
        if (tag == ACL_USER) {
            assert(acl_get_qualifier(entry, &qualifier) == 0);
            assert(*(uint32_t *)qualifier == 1234);
            assert(permset->bits == ACL_READ);
            assert(acl_free(qualifier) == 0);
        }
        ++count;
    }
    assert(count == 5);
    assert(acl_free(acl) == 0);

    acl = acl_init(0);
    assert(acl_set_file("/acl-target", ACL_TYPE_ACCESS, acl) == 0);
    assert(stored_count == 0);
    assert(acl_free(acl) == 0);

    acl = acl_init(5);
    add_entry(acl, ACL_USER_OBJ, 0, ACL_READ | ACL_WRITE | ACL_EXECUTE);
    add_entry(acl, ACL_USER, 1234, ACL_READ);
    add_entry(acl, ACL_GROUP_OBJ, 0, ACL_READ | ACL_EXECUTE);
    add_entry(acl, ACL_MASK, 0, ACL_READ | ACL_EXECUTE);
    add_entry(acl, ACL_OTHER, 0, 0);
    assert(acl_set_file("/acl-dir", ACL_TYPE_DEFAULT, acl) == 0);
    assert(acl_free(acl) == 0);
    assert(stored_default_count == 5);
    acl = acl_get_file("/acl-dir", ACL_TYPE_DEFAULT);
    assert(acl != NULL);
    count = 0;
    while (acl_get_entry(acl, count == 0 ? ACL_FIRST_ENTRY : ACL_NEXT_ENTRY,
                         &entry) == 1)
        ++count;
    assert(count == 5);
    assert(acl_free(acl) == 0);
    acl = acl_init(0);
    assert(acl_set_file("/acl-dir", ACL_TYPE_DEFAULT, acl) == 0);
    assert(stored_default_count == 0);
    assert(acl_free(acl) == 0);

    store_error = -ORB_FS_PERMISSION_DENIED;
    errno = 0;
    assert(acl_get_file("/acl-target", ACL_TYPE_ACCESS) == NULL);
    assert(errno == EACCES);
    return 0;
}
