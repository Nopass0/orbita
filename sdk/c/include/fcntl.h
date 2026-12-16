#ifndef ORBITA_FREESTANDING_FCNTL_H
#define ORBITA_FREESTANDING_FCNTL_H

/* POSIX *at adapters over the Orbita path ABI. AT_FDCWD addresses the
 * process cwd; AT_EMPTY_PATH on fstatat/fchmodat operates on the descriptor
 * argument; other directory descriptors return EBADF. */

#include <stddef.h>
#include <sys/stat.h>
#include <sys/types.h>

#define AT_FDCWD (-100)
#define AT_SYMLINK_NOFOLLOW 0x100
#define AT_REMOVEDIR 0x200
#define AT_EACCESS 0x200
#define AT_SYMLINK_FOLLOW 0x400
#define AT_EMPTY_PATH 0x1000

#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2
#define O_ACCMODE 3
#define O_CREAT 0x40
#define O_EXCL 0x80
#define O_TRUNC 0x200
#define O_APPEND 0x400
#define O_NONBLOCK 0x800
#define O_DIRECTORY 0x10000
#define O_CLOEXEC 0x80000

#define F_DUPFD 0
#define F_GETFD 1
#define F_SETFD 2
#define F_GETFL 3
#define F_SETFL 4
#define F_DUPFD_CLOEXEC 1030
#define F_GETLK 5
#define F_SETLK 6
#define F_SETLKW 7
#define FD_CLOEXEC 1

#ifdef __cplusplus
extern "C" {
#endif
int open(const char *path, int flags, ...);
int openat(int dirfd, const char *path, int flags, ...);
int fcntl(int descriptor, int command, ...);

int mkdirat(int dirfd, const char *path, mode_t mode);
int unlinkat(int dirfd, const char *path, int flags);
int renameat(int olddirfd, const char *old_path,
             int newdirfd, const char *new_path);
int fstatat(int dirfd, const char *path, struct stat *out, int flags);
int faccessat(int dirfd, const char *path, int mode, int flags);
int symlinkat(const char *target, int dirfd, const char *link_path);
ssize_t readlinkat(int dirfd, const char *path, char *buffer, size_t size);
int linkat(int olddirfd, const char *old_path,
           int newdirfd, const char *new_path, int flags);
int fchmodat(int dirfd, const char *path, mode_t mode, int flags);
int fchownat(int dirfd, const char *path, uid_t owner, gid_t group, int flags);

#ifdef __cplusplus
}
#endif

#endif
