#include <assert.h>
#include <errno.h>
#include <orbita.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#define mbstate_t orb_test_mbstate_t
#include <wchar.h>

static int slot;
int *orb_errno_location(void) { return &slot; }

/* This adapter test exercises errno mapping, not cwd resolution. */
int orb_path_absolute(const char *path, char *out, size_t capacity) {
    size_t length = strlen(path);
    if (length + 1 > capacity) { slot = ENAMETOOLONG; return -1; }
    memcpy(out, path, length + 1);
    return 0;
}

uint64_t orb_start_section(unsigned section, char *out, size_t cap) {
    static const char env[] = "KEY=initial\0NEXT=2";
    assert(section == 1);
    if (out) { assert(cap == sizeof env); memcpy(out, env, cap); }
    return sizeof env;
}

void *reallocarray(void *ptr, size_t n, size_t size) {
    assert(!size || n <= SIZE_MAX / size);
    return realloc(ptr, n * size);
}

static struct orb_stat metadata = { 9, 0, 0644, 42, 7 };
int64_t orb_std_stat(const void *p, size_t len, struct orb_stat *out) {
    assert(p && len == 1);
    *out = metadata;
    return 0;
}
int64_t orb_std_lstat(const void *p, size_t len, struct orb_stat *out) {
    assert(p && len == 1);
    *out = metadata;
    return 0;
}
int64_t orb_std_chmod(const void *p, size_t len, uint32_t mode) {
    assert(p && len == 1 && mode == 0600);
    return -ORB_FS_UNSUPPORTED;
}
int orb_std_delete(const void *p, size_t len) {
    assert(p && len == 1);
    return ORB_FS_NOT_FOUND;
}
int64_t orb_std_rename(const void *p, size_t n, const void *q, size_t m) {
    assert(p && n == 1 && q && m == 2);
    return -ORB_FS_BUSY;
}
int64_t orb_std_link(const void *old_path, size_t old_len,
                     const void *new_path, size_t new_len) {
    (void)old_path; (void)old_len; (void)new_path; (void)new_len;
    return 0;
}
int64_t orb_std_symlink(const void *target, size_t target_len,
                        const void *link, size_t link_len) {
    assert(target && target_len == 1 && link && link_len == 2);
    return 0;
}
int64_t orb_std_readlink(const void *p, size_t n, void *out, size_t cap) {
    assert(p && n == 1 && out == NULL && cap == 0);
    return -ORB_FS_INVALID_ARGUMENT;
}
int64_t orb_std_truncate(const void *p, size_t n, uint64_t size) {
    assert(p && n == 1);
    (void)size;
    return 0;
}
int64_t orb_fd_stat(uint64_t token, struct orb_stat *out) {
    if (token == 0 || out == NULL) return -ORB_FS_BAD_DESCRIPTOR;
    *out = (struct orb_stat){9, 0, 0644, 42, 7};
    return 0;
}
int64_t orb_fd_chmod(uint64_t token, uint32_t mode) {
    return token != 0 && mode == 0600 ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}

int main(void) {
    assert(!strcmp(getenv("KEY"), "initial"));
    assert(!setenv("KEY", "x", 0) && !strcmp(getenv("KEY"), "initial"));
    assert(!setenv("KEY", getenv("KEY") + 1, 1) && !strcmp(getenv("KEY"), "nitial"));
    assert(!unsetenv("KEY") && !unsetenv("KEY") && !getenv("KEY"));
    assert(!strcmp(getenv("NEXT"), "2"));
    assert(!setenv("NEW", "", 1) && !*getenv("NEW"));
    assert(setenv("", "val", 0) == -1 && errno == EINVAL);
    assert(unsetenv("K=") == -1 && errno == EINVAL);
    struct stat st;
    assert(!stat("a", &st) && S_ISREG(st.st_mode) && st.st_size == 9
           && st.st_uid == 42 && st.st_gid == 7);
    metadata.kind = 1;
    assert(!stat("b", &st) && S_ISDIR(st.st_mode));
    metadata.size = UINT64_MAX;
    assert(stat("c", &st) == -1 && errno == EOVERFLOW && st.st_size == 9);
    assert(chmod("f", S_IFREG | 0600) == -1 && errno == EINVAL);
    assert(remove("a") == -1 && errno == ENOENT);
    assert(rename("a", "bc") == -1 && errno == EBUSY);
    wchar_t buf[4] = {1,2,3,4};
    assert(wcpncpy(buf, L"abcd", 3) == buf + 3 && buf[3] == 4);
    assert(wcsnlen(buf, 3) == 3 && wcpncpy(buf, L"a", 3) == buf + 1);
    assert(!buf[1] && !buf[2] && buf[3] == 4);
    wchar_t *copy = wcsdup(buf);
    assert(copy && wcpcpy(buf, copy) == buf + 1 && copy[0] == L'a');
    free(copy);
    return 0;
}
