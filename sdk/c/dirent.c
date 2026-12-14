/* Directory streams over the Orbita listing ABI. */
#include "dirent.h"
#include "errno.h"
#include "orbita.h"
#include "path_internal.h"
#include "stdlib.h"
#include <string.h>

struct orb_dir {
    char *listing;
    size_t length;
    size_t offset;
    struct dirent entry;
};

static int listing_errno(int64_t status)
{
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        default: return EIO;
    }
}

DIR *opendir(const char *path)
{
    if (path == NULL) {
        errno = EINVAL;
        return NULL;
    }
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return NULL;
    const size_t path_length = strlen(absolute);
    const int64_t needed = orb_std_list(absolute, path_length, NULL, 0);
    if (needed < 0) {
        errno = listing_errno(needed);
        return NULL;
    }
    DIR *directory = malloc(sizeof *directory);
    if (directory == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    directory->listing = malloc((size_t)needed + 1);
    if (directory->listing == NULL) {
        free(directory);
        errno = ENOMEM;
        return NULL;
    }
    const int64_t copied = needed == 0 ? 0
        : orb_std_list(absolute, path_length, directory->listing, (size_t)needed);
    if (copied < 0) {
        const int saved = listing_errno(copied);
        free(directory->listing);
        free(directory);
        errno = saved;
        return NULL;
    }
    directory->length = (size_t)copied;
    directory->listing[copied] = '\0';
    directory->offset = 0;
    memset(&directory->entry, 0, sizeof directory->entry);
    return directory;
}

struct dirent *readdir(DIR *directory)
{
    if (directory == NULL) {
        errno = EBADF;
        return NULL;
    }
    while (directory->offset < directory->length) {
        const size_t start = directory->offset;
        size_t end = start;
        while (end < directory->length && directory->listing[end] != '\n') ++end;
        directory->offset = end < directory->length ? end + 1 : end;
        size_t name_length = end - start;
        if (name_length == 0) continue;
        unsigned char type = DT_REG;
        if (directory->listing[end - 1] == '/') {
            type = DT_DIR;
            --name_length;
        }
        if (name_length == 0) continue;
        if ((name_length == 1 && directory->listing[start] == '.')
            || (name_length == 2 && directory->listing[start] == '.'
                && directory->listing[start + 1] == '.')) continue;
        if (name_length > sizeof directory->entry.d_name - 1) {
            name_length = sizeof directory->entry.d_name - 1;
        }
        memcpy(directory->entry.d_name, directory->listing + start, name_length);
        directory->entry.d_name[name_length] = '\0';
        directory->entry.d_type = type;
        directory->entry.d_ino = (unsigned long)(start + 1);
        return &directory->entry;
    }
    return NULL;
}

int closedir(DIR *directory)
{
    if (directory == NULL) {
        errno = EBADF;
        return -1;
    }
    free(directory->listing);
    free(directory);
    return 0;
}

void rewinddir(DIR *directory)
{
    if (directory != NULL) directory->offset = 0;
}

long telldir(DIR *directory)
{
    if (directory == NULL) {
        errno = EBADF;
        return -1;
    }
    return (long)directory->offset;
}

void seekdir(DIR *directory, long position)
{
    if (directory == NULL || position < 0) {
        errno = EINVAL;
        return;
    }
    const size_t offset = (size_t)position;
    directory->offset = offset < directory->length ? offset : directory->length;
}

int alphasort(const struct dirent **left, const struct dirent **right) {
    return strcoll((*left)->d_name, (*right)->d_name);
}

int scandir(const char *path, struct dirent ***out,
            int (*select_entry)(const struct dirent *),
            int (*compare)(const struct dirent **, const struct dirent **)) {
    if (!out) { errno = EINVAL; return -1; }
    DIR *dir = opendir(path);
    if (!dir) return -1;
    struct dirent **items = NULL;
    size_t count = 0, capacity = 0;
    int error = ENOMEM;
    struct dirent *entry;
    while ((entry = readdir(dir))) {
        if (select_entry && !select_entry(entry)) continue;
        if (count == INT32_MAX) { error = EOVERFLOW; goto fail; }
        if (count == capacity) {
            capacity = capacity ? capacity * 2 : 8;
            struct dirent **grown = realloc(items, capacity * sizeof *items);
            if (!grown) goto fail;
            items = grown;
        }
        struct dirent *copy = malloc(sizeof *copy);
        if (!copy) goto fail;
        *copy = *entry;
        /* Keep the typed comparator local to this call, including nested scans. */
        size_t i = count++;
        while (compare && i) {
            const struct dirent *a = items[i - 1], *b = copy;
            if (compare(&a, &b) <= 0) break;
            items[i] = items[i - 1];
            --i;
        }
        items[i] = copy;
    }
    closedir(dir);
    *out = items;
    return (int)count;
fail:
    closedir(dir);
    while (count) free(items[--count]);
    free(items);
    errno = error;
    return -1;
}
