/* Exercise <dirent.h> against a canned directory listing. */
#include <assert.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include "dirent.h"
#include "errno.h"
#include "orbita.h"

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

/* Directory fixtures are absolute; only pass-through is required. */
int orb_path_absolute(const char *path, char *out, size_t capacity) {
    size_t length = strlen(path);
    if (length + 1 > capacity) { error_slot = ENAMETOOLONG; return -1; }
    memcpy(out, path, length + 1);
    return 0;
}

static const char *canned;
static int64_t canned_status;

int64_t orb_test_list(const void *path, size_t length, void *out, size_t capacity) {
    (void)path;
    (void)length;
    if (canned_status < 0) return canned_status;
    const size_t needed = strlen(canned);
    if (out == NULL && capacity == 0) return (int64_t)needed;
    if (capacity < needed) return -ORB_FS_BUFFER_TOO_SMALL;
    memcpy(out, canned, needed);
    return (int64_t)needed;
}

static int regular(const struct dirent *entry) { return entry->d_type == DT_REG; }

int main(void) {
    canned_status = 0;
    canned = "alpha.txt\nbeta/\n.\n..\n";
    DIR *directory = orb_test_opendir("/fake");
    assert(directory != NULL);
    struct dirent *entry = orb_test_readdir(directory);
    assert(entry != NULL && !strcmp(entry->d_name, "alpha.txt") && entry->d_type == DT_REG);
    assert(entry->d_ino != 0);
    entry = orb_test_readdir(directory);
    assert(entry != NULL && !strcmp(entry->d_name, "beta") && entry->d_type == DT_DIR);
    assert(orb_test_readdir(directory) == NULL);
    assert(error_slot == 0 || error_slot == 33); /* end leaves errno alone */

    orb_test_rewinddir(directory);
    assert(orb_test_telldir(directory) == 0);
    entry = orb_test_readdir(directory);
    assert(entry != NULL && !strcmp(entry->d_name, "alpha.txt"));
    const long cookie = orb_test_telldir(directory);
    assert(cookie > 0);
    assert(orb_test_readdir(directory) != NULL);
    orb_test_seekdir(directory, cookie);
    entry = orb_test_readdir(directory);
    assert(entry != NULL && !strcmp(entry->d_name, "beta"));
    assert(orb_test_closedir(directory) == 0);
    error_slot = 0;
    assert(orb_test_closedir(NULL) == -1 && error_slot == EBADF);

    canned_status = -ORB_FS_NOT_FOUND;
    error_slot = 0;
    assert(orb_test_opendir("/missing") == NULL && error_slot == ENOENT);
    canned_status = -ORB_FS_UNSUPPORTED;
    assert(orb_test_opendir("/x") == NULL && error_slot == ENOTSUP);
    error_slot = 0;
    assert(orb_test_opendir(NULL) == NULL && error_slot == EINVAL);

    canned_status = 0;
    canned = "";
    directory = orb_test_opendir("/empty");
    assert(directory != NULL && orb_test_readdir(directory) == NULL);
    assert(orb_test_closedir(directory) == 0);

    static char long_name[300];
    memset(long_name, 'n', sizeof long_name - 1);
    long_name[sizeof long_name - 1] = 0;
    static char listing[400];
    strcpy(listing, long_name);
    strcat(listing, "\n");
    canned = listing;
    directory = orb_test_opendir("/long");
    entry = orb_test_readdir(directory);
    assert(entry != NULL && strlen(entry->d_name) == 255);
    assert(orb_test_closedir(directory) == 0);
    canned = "z\nsub/\na\nb\n";
    struct dirent **list;
    int count = scandir("/fake", &list, regular, alphasort);
    assert(count == 3 && !strcmp(list[0]->d_name, "a") && !strcmp(list[2]->d_name, "z"));
    while (count) free(list[--count]);
    free(list);
    canned = "";
    assert(scandir("/fake", &list, NULL, NULL) == 0 && !list);
    assert(scandir("/fake", NULL, NULL, NULL) == -1 && errno == EINVAL);
    return 0;
}
