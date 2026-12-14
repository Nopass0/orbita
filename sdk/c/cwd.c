/* Process-local current directory and POSIX path entry points.
 *
 * The kernel volume API accepts absolute UTF-8 paths.  This file keeps the
 * cwd from PROCESS_START, normalises relative paths and exposes the POSIX
 * subset implemented by the C SDK.  It is not a kernel descriptor or Linux
 * file-descriptor table. */
#include "path_internal.h"
#include "errno.h"
#include "orbita.h"
#include "stdlib.h"
#include "string.h"
#include "sys/stat.h"
#include "unistd.h"
#include <stdint.h>

static char process_directory[ORB_PATH_MAX];
static int directory_loaded;

int orb_path_errno(int64_t status)
{
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        case -ORB_FS_BUSY: return EBUSY;
        case -ORB_FS_BUFFER_TOO_SMALL: return ERANGE;
        default: return EIO;
    }
}

static void load_directory(void)
{
    if (directory_loaded) return;
    directory_loaded = 1;
    const uint64_t size = orb_process_start(2, NULL, 0);
    if (size == UINT64_MAX || size == 0 || size >= ORB_PATH_MAX) {
        process_directory[0] = '/';
        process_directory[1] = '\0';
        return;
    }
    if (orb_process_start(2, process_directory, ORB_PATH_MAX - 1) != size) {
        process_directory[0] = '/';
        process_directory[1] = '\0';
        return;
    }
    process_directory[size] = '\0';
    if (process_directory[0] != '/') {
        process_directory[0] = '/';
        process_directory[1] = '\0';
    }
}

const char *orb_process_cwd(void)
{
    load_directory();
    return process_directory;
}

/* Build an absolute normalised path.  Components are copied with a fixed
 * stack buffer; "." is ignored and ".." removes the previous component. */
int orb_path_absolute(const char *path, char *out, size_t capacity)
{
    if (path == NULL || out == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (*path == '\0') {
        errno = ENOENT;
        return -1;
    }
    if (capacity < 2) {
        errno = ERANGE;
        return -1;
    }

    size_t length = 0;
    if (path[0] != '/') {
        load_directory();
        const size_t base = strlen(process_directory);
        if (base + 1 > capacity) {
            errno = ENAMETOOLONG;
            return -1;
        }
        memcpy(out, process_directory, base);
        length = base;
    }

    const char *cursor = path;
    while (*cursor != '\0') {
        while (*cursor == '/') ++cursor;
        if (*cursor == '\0') break;
        const char *start = cursor;
        while (*cursor != '\0' && *cursor != '/') ++cursor;
        const size_t part = (size_t)(cursor - start);

        if (part == 1 && start[0] == '.') continue;
        if (part == 2 && start[0] == '.' && start[1] == '.') {
            while (length > 0 && out[length - 1] == '/') --length;
            while (length > 0 && out[length - 1] != '/') --length;
            if (length > 0) --length;
            continue;
        }

        if (length + 1 + part + 1 > capacity) {
            errno = ENAMETOOLONG;
            return -1;
        }
        if (length == 0 || out[length - 1] != '/') out[length++] = '/';
        memcpy(out + length, start, part);
        length += part;
    }

    if (length == 0) out[length++] = '/';
    out[length] = '\0';
    return 0;
}

char *getcwd(char *buffer, size_t size)
{
    const char *cwd = orb_process_cwd();
    const size_t needed = strlen(cwd) + 1;
    int allocated = 0;
    if (buffer == NULL) {
        if (size == 0) size = needed;
        buffer = malloc(size);
        if (buffer == NULL) {
            errno = ENOMEM;
            return NULL;
        }
        allocated = 1;
    }
    if (size == 0) {
        if (allocated) free(buffer);
        errno = EINVAL;
        return NULL;
    }
    if (needed > size) {
        if (allocated) free(buffer);
        errno = ERANGE;
        return NULL;
    }
    memcpy(buffer, cwd, needed);
    return buffer;
}

int chdir(const char *path)
{
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    const int64_t result = orb_std_stat(absolute, strlen(absolute), &info);
    if (result != 0) {
        errno = orb_path_errno(result);
        return -1;
    }
    if (info.kind != 1) {
        errno = ENOTDIR;
        return -1;
    }
    const size_t length = strlen(absolute);
    if (length >= sizeof process_directory) {
        errno = ENAMETOOLONG;
        return -1;
    }
    memcpy(process_directory, absolute, length + 1);
    directory_loaded = 1;
    return 0;
}

int mkdir(const char *path, mode_t mode)
{
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    const int64_t existing = orb_std_stat(absolute, strlen(absolute), &info);
    if (existing == 0) {
        errno = EEXIST;
        return -1;
    }
    if (existing != -ORB_FS_NOT_FOUND) {
        errno = orb_path_errno(existing);
        return -1;
    }
    const int64_t created = orb_std_mkdir(absolute, strlen(absolute));
    if (created != 0) {
        errno = orb_path_errno(created);
        return -1;
    }
    if ((mode & 07777) != 0)
        (void)orb_std_chmod(absolute, strlen(absolute), mode & 07777);
    return 0;
}

int unlink(const char *path)
{
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    /* A symbolic link must be removable even when its target is absent, so
     * probe the link itself before following it with stat. */
    if (orb_std_readlink(absolute, strlen(absolute), NULL, 0) < 0) {
        struct orb_stat info;
        const int64_t existing = orb_std_stat(absolute, strlen(absolute), &info);
        if (existing != 0) {
            errno = orb_path_errno(existing);
            return -1;
        }
        if (info.kind == 1) {
            errno = EISDIR;
            return -1;
        }
    }
    const int64_t removed = orb_std_delete(absolute, strlen(absolute));
    if (removed != 0) {
        errno = orb_path_errno(removed);
        return -1;
    }
    return 0;
}

int rmdir(const char *path)
{
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    if (orb_std_readlink(absolute, strlen(absolute), NULL, 0) >= 0) {
        errno = ENOTDIR;
        return -1;
    }
    struct orb_stat info;
    const int64_t existing = orb_std_stat(absolute, strlen(absolute), &info);
    if (existing != 0) {
        errno = orb_path_errno(existing);
        return -1;
    }
    if (info.kind != 1) {
        errno = ENOTDIR;
        return -1;
    }
    const int64_t removed = orb_std_delete(absolute, strlen(absolute));
    if (removed != 0) {
        errno = orb_path_errno(removed);
        return -1;
    }
    return 0;
}
