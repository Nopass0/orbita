#ifndef ORBITA_FREESTANDING_FCNTL_H
#define ORBITA_FREESTANDING_FCNTL_H

/* POSIX *at adapters over the Orbita path ABI. Only AT_FDCWD is backed by a
 * real directory handle; other directory descriptors return EBADF. */

#include <stddef.h>
#include <sys/stat.h>
#include <sys/types.h>

#define AT_FDCWD (-100)
#define AT_SYMLINK_NOFOLLOW 0x100
#define AT_REMOVEDIR 0x200
#define AT_EACCESS 0x200
#define AT_EMPTY_PATH 0x1000

#ifdef __cplusplus
extern "C" {
#endif

int mkdirat(int dirfd, const char *path, mode_t mode);
int unlinkat(int dirfd, const char *path, int flags);
int renameat(int olddirfd, const char *old_path,
             int newdirfd, const char *new_path);
int fstatat(int dirfd, const char *path, struct stat *out, int flags);
int faccessat(int dirfd, const char *path, int mode, int flags);
int symlinkat(const char *target, int dirfd, const char *link_path);
ssize_t readlinkat(int dirfd, const char *path, char *buffer, size_t size);

#ifdef __cplusplus
}
#endif

#endif
