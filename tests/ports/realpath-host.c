/* Host check of realpath with a mocked VFS tree. */
#include <assert.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "orbita.h"

struct entry {
    const char *path;
    const char *target;
    int directory;
};

static const struct entry tree[] = {
    {"/", NULL, 1},
    {"/a", NULL, 1},
    {"/a/b", NULL, 0},
    {"/link", "a/b", -1},
    {"/abs", "/a/b", -1},
    {"/dirlink", "a", -1},
    {"/loop", "loop", -1},
    {"/a/up", "../a/b", -1},
    {"/missinglink", "absent", -1},
};

static const struct entry *lookup(const char *path) {
    for (size_t i = 0; i < sizeof tree / sizeof tree[0]; ++i) {
        if (strcmp(tree[i].path, path) == 0) return &tree[i];
    }
    return NULL;
}

int64_t orb_test_stat(const void *path, size_t length, struct orb_stat *out) {
    (void)length;
    const struct entry *entry = lookup((const char *)path);
    if (entry == NULL || entry->directory < 0) return -1;
    if (out != NULL) {
        out->kind = (uint32_t)entry->directory;
        out->size = 0;
        out->mode = 0755;
    }
    return 0;
}

int64_t orb_test_readlink(const void *path, size_t length, void *out,
                                  size_t capacity) {
    (void)length;
    const struct entry *entry = lookup((const char *)path);
    if (entry == NULL || entry->directory >= 0) return -1;
    const size_t target_length = strlen(entry->target);
    if (out == NULL) return (int64_t)target_length;
    const size_t copied = target_length < capacity ? target_length : capacity;
    memcpy(out, entry->target, copied);
    return (int64_t)copied;
}

char *orb_test_getcwd(char *buffer, size_t size) {
    if (buffer == NULL || size < 3) return NULL;
    memcpy(buffer, "/a", 3);
    return buffer;
}

static void expect(const char *input, const char *expected) {
    char buffer[4096];
    char *result = realpath(input, buffer);
    assert(result != NULL);
    assert(result == buffer);
    assert(strcmp(buffer, expected) == 0);
}

int main(void) {
    expect("/a/./b", "/a/b");
    expect("/a/../a/b", "/a/b");
    expect("/a//b", "/a/b");
    expect("b", "/a/b");
    expect("./b", "/a/b");
    expect("/link", "/a/b");
    expect("/abs", "/a/b");
    expect("/dirlink/b", "/a/b");
    expect("/a/up", "/a/b");
    expect("/", "/");
    expect("/a/", "/a");

    char buffer[4096];
    errno = 0;
    assert(realpath("/missing", buffer) == NULL && errno == ENOENT);
    errno = 0;
    assert(realpath("/missinglink", buffer) == NULL && errno == ENOENT);
    errno = 0;
    assert(realpath("/loop", buffer) == NULL && errno == ELOOP);
    errno = 0;
    assert(realpath(NULL, buffer) == NULL && errno == EINVAL);
    errno = 0;
    assert(realpath("", buffer) == NULL && errno == ENOENT);
    errno = 0;
    assert(realpath("/a/b/", buffer) == NULL && errno == ENOTDIR);

    char *heap = realpath("/a/b", NULL);
    assert(heap != NULL && strcmp(heap, "/a/b") == 0);
    free(heap);
    return 0;
}

