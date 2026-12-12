#ifndef ORBITA_FREESTANDING_SYS_STAT_H
#define ORBITA_FREESTANDING_SYS_STAT_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* This is the Orbita SDK layout, not the Linux struct stat ABI. */
typedef uint32_t mode_t;
struct stat {
    mode_t st_mode;
    int64_t st_size;
};

#define S_IFMT  0170000U
#define S_IFREG 0100000U
#define S_IFDIR 0040000U
#define S_ISREG(mode) (((mode) & S_IFMT) == S_IFREG)
#define S_ISDIR(mode) (((mode) & S_IFMT) == S_IFDIR)
#define S_IRUSR 0400U
#define S_IWUSR 0200U
#define S_IXUSR 0100U
#define S_IRGRP 0040U
#define S_IWGRP 0020U
#define S_IXGRP 0010U
#define S_IROTH 0004U
#define S_IWOTH 0002U
#define S_IXOTH 0001U
#define S_IRWXU (S_IRUSR | S_IWUSR | S_IXUSR)
#define S_IRWXG (S_IRGRP | S_IWGRP | S_IXGRP)
#define S_IRWXO (S_IROTH | S_IWOTH | S_IXOTH)
#define S_ISUID 04000U
#define S_ISGID 02000U
#define S_ISVTX 01000U

/* Report regular file size and type or a directory with size zero.
 * On failure return -1/set errno without modifying the caller's result. */
int stat(const char *path, struct stat *result);
/* Modify only Orbita's in-session permission metadata, not access control.
 * Reject type bits in mode. Returns zero on success or -1 with errno. */
int chmod(const char *path, mode_t mode);

#ifdef __cplusplus
}
#endif
#endif
