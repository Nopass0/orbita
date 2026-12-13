/* Host check of glob expansion against a mocked flat VFS. */
#include <assert.h>
#include <glob.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "orbita.h"

struct listing {
    const char *path;
    const char *entries;
};

static const struct listing listings[] = {
    {"/", "a\nb\nfile.txt\n.hidden"},
    {"/a", "b\nc.txt"},
    {"/b", "z.txt"},
    {"/a/b", ""},
};

static const struct listing *find_listing(const char *path) {
    for (size_t i = 0; i < sizeof listings / sizeof listings[0]; ++i) {
        if (strcmp(listings[i].path, path) == 0) return &listings[i];
    }
    return NULL;
}

int64_t orb_test_list(const void *path, size_t length, void *out, size_t capacity) {
    (void)length;
    char absolute[256];
    const char *name = (const char *)path;
    if (strcmp(name, ".") == 0) {
        name = "/";
    } else if (name[0] != '/') {
        absolute[0] = '/';
        const size_t size = strlen(name);
        memcpy(absolute + 1, name, size + 1);
        name = absolute;
    }
    const struct listing *listing = find_listing(name);
    if (listing == NULL) return -1;
    const size_t needed = strlen(listing->entries);
    if (out == NULL) return (int64_t)needed;
    const size_t copied = needed < capacity ? needed : capacity;
    memcpy(out, listing->entries, copied);
    return (int64_t)copied;
}

int64_t orb_test_stat(const void *path, size_t length, struct orb_stat *out) {
    (void)length;
    char absolute[256];
    const char *name = (const char *)path;
    if (name[0] != '/') {
        absolute[0] = '/';
        const size_t size = strlen(name);
        memcpy(absolute + 1, name, size + 1);
        name = absolute;
    }
    int kind = 0;
    if (strcmp(name, "/") == 0 || strcmp(name, "/a") == 0 ||
        strcmp(name, "/b") == 0 || strcmp(name, "/a/b") == 0) {
        kind = 1;
    } else if (strcmp(name, "/file.txt") != 0 && strcmp(name, "/a/c.txt") != 0 &&
               strcmp(name, "/b/z.txt") != 0 && strcmp(name, "/.hidden") != 0) {
        return -1;
    }
    if (out != NULL) {
        out->kind = (uint32_t)kind;
        out->size = 0;
        out->mode = 0644;
    }
    return 0;
}

static int expect(glob_t *result, size_t index, const char *text) {
    return result->gl_pathv[index] != NULL &&
           strcmp(result->gl_pathv[index], text) == 0;
}

int main(void) {
    glob_t result;
    memset(&result, 0, sizeof result);
    assert(glob("*.txt", 0, 0, &result) == 0);
    assert(result.gl_pathc == 1 && expect(&result, 0, "file.txt"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("/*.txt", 0, 0, &result) == 0);
    assert(result.gl_pathc == 1 && expect(&result, 0, "/file.txt"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("*", 0, 0, &result) == 0);
    assert(result.gl_pathc == 3);
    assert(expect(&result, 0, "a") && expect(&result, 1, "b") &&
           expect(&result, 2, "file.txt"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("*", GLOB_PERIOD, 0, &result) == 0);
    assert(result.gl_pathc == 4 && expect(&result, 0, ".hidden"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("a/*", 0, 0, &result) == 0);
    assert(result.gl_pathc == 2 && expect(&result, 0, "a/b") &&
           expect(&result, 1, "a/c.txt"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("a/*", GLOB_MARK, 0, &result) == 0);
    assert(result.gl_pathc == 2 && expect(&result, 0, "a/b/") &&
           expect(&result, 1, "a/c.txt"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("[ab]", 0, 0, &result) == 0);
    assert(result.gl_pathc == 2 && expect(&result, 0, "a") &&
           expect(&result, 1, "b"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("a/b", GLOB_MARK, 0, &result) == 0);
    assert(result.gl_pathc == 1 && expect(&result, 0, "a/b/"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("/", 0, 0, &result) == 0 && result.gl_pathc == 1);
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("missing*", 0, 0, &result) == GLOB_NOMATCH);
    memset(&result, 0, sizeof result);
    assert(glob("missing*", GLOB_NOCHECK, 0, &result) == 0);
    assert(result.gl_pathc == 1 && expect(&result, 0, "missing*"));
    globfree(&result);

    memset(&result, 0, sizeof result);
    result.gl_offs = 2;
    assert(glob("*.txt", GLOB_DOOFFS, 0, &result) == 0);
    assert(result.gl_pathc == 1);
    assert(result.gl_pathv[0] == NULL && result.gl_pathv[1] == NULL);
    assert(expect(&result, 2, "file.txt") && result.gl_pathv[3] == NULL);
    globfree(&result);

    memset(&result, 0, sizeof result);
    assert(glob("*", 0, 0, &result) == 0);
    assert(glob("a/*", GLOB_APPEND, 0, &result) == 0);
    assert(result.gl_pathc == 5);
    globfree(&result);

    return 0;
}
