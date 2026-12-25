#ifndef ORBITA_SYS_ACL_H
#define ORBITA_SYS_ACL_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Minimal POSIX access-ACL surface over Orbita's VFS. The extended ACL is
 * stored per inode and replaces mode-bit checks while present. */

typedef uint16_t acl_tag_t;
typedef uint32_t acl_perm_t;
typedef int acl_type_t;

#define ACL_USER_OBJ ((acl_tag_t)0x01)
#define ACL_USER     ((acl_tag_t)0x02)
#define ACL_GROUP_OBJ ((acl_tag_t)0x04)
#define ACL_GROUP    ((acl_tag_t)0x08)
#define ACL_MASK     ((acl_tag_t)0x10)
#define ACL_OTHER    ((acl_tag_t)0x20)

#define ACL_READ    ((acl_perm_t)0x04)
#define ACL_WRITE   ((acl_perm_t)0x02)
#define ACL_EXECUTE ((acl_perm_t)0x01)

#define ACL_TYPE_ACCESS 0
#define ACL_TYPE_DEFAULT 1

#define ACL_FIRST_ENTRY 0
#define ACL_NEXT_ENTRY 1

struct orb_acl_permset {
    uint32_t bits;
};

struct orb_acl_entry {
    acl_tag_t tag;
    uint32_t id;
    struct orb_acl_permset permset;
};

struct orb_acl {
    int count;
    int cursor;
    int capacity;
    struct orb_acl_entry entries[64];
};

typedef struct orb_acl *acl_t;
typedef struct orb_acl_entry *acl_entry_t;
typedef struct orb_acl_permset *acl_permset_t;

acl_t acl_init(int count);
int acl_create_entry(acl_t *acl, acl_entry_t *entry);
int acl_get_entry(acl_t acl, int entry_id, acl_entry_t *entry);
int acl_get_tag_type(acl_entry_t entry, acl_tag_t *tag);
int acl_set_tag_type(acl_entry_t entry, acl_tag_t tag);
int acl_get_qualifier(acl_entry_t entry, void **qualifier);
int acl_set_qualifier(acl_entry_t entry, const void *qualifier);
int acl_get_permset(acl_entry_t entry, acl_permset_t *permset);
int acl_set_permset(acl_entry_t entry, acl_permset_t permset);
int acl_add_perm(acl_permset_t permset, acl_perm_t perm);
int acl_clear_perms(acl_permset_t permset);
int acl_free(void *object);

acl_t acl_get_file(const char *path, acl_type_t type);
int acl_set_file(const char *path, acl_type_t type, acl_t acl);

#ifdef __cplusplus
}
#endif

#endif
