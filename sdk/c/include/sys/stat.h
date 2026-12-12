#ifndef ORBITA_SYS_STAT_H
#define ORBITA_SYS_STAT_H
#include <sys/types.h>

#define S_IFMT  0170000
#define S_IFREG 0100000
#define S_IFDIR 0040000
#define S_ISREG(m) (((m) & S_IFMT) == S_IFREG)
#define S_ISDIR(m) (((m) & S_IFMT) == S_IFDIR)
#define S_IRWXU 0700
#define S_IRUSR 0400
#define S_IWUSR 0200
#define S_IXUSR 0100
#define S_IRWXG 0070
#define S_IRGRP 0040
#define S_IWGRP 0020
#define S_IXGRP 0010
#define S_IRWXO 0007
#define S_IROTH 0004
#define S_IWOTH 0002
#define S_IXOTH 0001

#ifdef __cplusplus
extern "C" {
#endif
/* Orbita exposes type, permission bits, byte length and stored owner ids. */
struct stat { mode_t st_mode; off_t st_size; uid_t st_uid; gid_t st_gid; };
int stat(const char *path, struct stat *out);
/* Create a directory (the ABI also creates missing parents). The mode is
 * applied as permission bits when the volume stores them. */
int mkdir(const char *path, mode_t mode);
/* Descriptor metadata and permission changes without resolving a path. */
int fstat(int descriptor, struct stat *out);
int fchmod(int descriptor, mode_t mode);
/* Stored metadata only. The VFS does not enforce access checks yet. */
int chmod(const char *path, mode_t mode);
#ifdef __cplusplus
}
#endif
#endif
