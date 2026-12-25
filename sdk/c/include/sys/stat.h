#ifndef ORBITA_FREESTANDING_SYS_STAT_H
#define ORBITA_FREESTANDING_SYS_STAT_H

#include <sys/types.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* This is the Orbita SDK layout, not the Linux struct stat ABI. */
struct stat {
    mode_t st_mode;
    off_t st_size;
    uid_t st_uid;
    gid_t st_gid;
};

#define S_IFMT  0170000U
#define S_IFREG 0100000U
#define S_IFDIR 0040000U
#define S_IFLNK 0120000U
#define S_ISREG(mode) (((mode) & S_IFMT) == S_IFREG)
#define S_ISDIR(mode) (((mode) & S_IFMT) == S_IFDIR)
#define S_ISLNK(mode) (((mode) & S_IFMT) == S_IFLNK)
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

/* Report regular file size/type, directory size zero and stored owner ids.
 * On failure return -1/set errno without modifying the caller's result. */
int stat(const char *path, struct stat *result);
/* Like stat, but does not follow a final symbolic link: reports the link
 * itself (S_ISLNK) and its target length as st_size. */
int lstat(const char *path, struct stat *result);
/* Modify only Orbita's in-session permission metadata, not access control. */
int chmod(const char *path, mode_t mode);
/* Create a directory; the ABI also creates missing parents. */
int mkdir(const char *path, mode_t mode);
/* Descriptor metadata and permission changes without resolving a path. */
int fstat(int descriptor, struct stat *result);
int fchmod(int descriptor, mode_t mode);

#ifdef __cplusplus
}
#endif

#endif
