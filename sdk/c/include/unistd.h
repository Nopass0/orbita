#ifndef ORBITA_FREESTANDING_UNISTD_H
#define ORBITA_FREESTANDING_UNISTD_H

/* POSIX-style adapters over the Orbita descriptor ABI. Descriptors are the
 * session-local tokens returned by the orb_fd_* functions; this is not a
 * Linux file-descriptor table. */
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#include <sys/types.h>

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

#define F_OK 0
#define X_OK 1
#define W_OK 2
#define R_OK 4

#ifndef SEEK_SET
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#endif

/* Read/write up to count bytes on a descriptor. Return the byte count or -1
 * with errno. A short read is not EOF; zero means EOF. */
ssize_t read(int descriptor, void *buffer, size_t count);
ssize_t write(int descriptor, const void *buffer, size_t count);
/* Release a descriptor. Returns 0 or -1 with errno. */
int close(int descriptor);
/* Move a read descriptor. Returns the new offset or -1 with errno. */
off_t lseek(int descriptor, off_t offset, int whence);
/* Only F_OK is enforced: the ABI has no permission checks, so W_OK/R_OK/X_OK
 * are accepted and succeed when the path exists. Returns 0 or -1 with errno. */
int access(const char *path, int mode);
/* Process-local cwd. chdir verifies that the target is a directory; getcwd
 * accepts a caller buffer or allocates when buffer is NULL. */
char *getcwd(char *buffer, size_t size);
int chdir(const char *path);
/* Remove a regular file or an empty directory. */
int unlink(const char *path);
int rmdir(const char *path);
/* Hard and symbolic links, file resizing and flushing. */
int link(const char *old_path, const char *new_path);
int symlink(const char *target, const char *link_path);
ssize_t readlink(const char *path, char *buffer, size_t size);
int truncate(const char *path, off_t size);
int ftruncate(int descriptor, off_t size);
int fsync(int descriptor);
int fdatasync(int descriptor);
/* Store owner/group ids on the file behind a descriptor. The VFS records
 * ownership but does not enforce it. `(uid_t)-1`/`(gid_t)-1` leave a field
 * unchanged. Returns 0 or -1 with errno. */
int fchown(int descriptor, uid_t owner, gid_t group);
/* The current native launch ID, stable across synchronous child runs. */
pid_t getpid(void);
/* Effective identity. Root may change it with seteuid/setegid; a non-root
 * process may only repeat its current identity. */
uid_t getuid(void);
uid_t geteuid(void);
gid_t getgid(void);
gid_t getegid(void);
int getresuid(uid_t *real, uid_t *effective, uid_t *saved);
int getresgid(gid_t *real, gid_t *effective, gid_t *saved);
int setuid(uid_t uid);
int seteuid(uid_t uid);
int setgid(gid_t gid);
int setegid(gid_t gid);
int setresuid(uid_t real, uid_t effective, uid_t saved);
int setresgid(gid_t real, gid_t effective, gid_t saved);
/* No terminal device exists in the ABI; always reports false. */
int isatty(int descriptor);
/* Terminate without flushing (stdio is unbuffered). */
#ifdef __cplusplus
[[noreturn]] void _exit(int status);
#else
_Noreturn void _exit(int status);
#endif
/* Wait using the guest millisecond counter (no POSIX signal interruption).
 * Zero means the interval elapsed. If ticks stop, return the unslept whole
 * seconds rounded up; if ticks go backwards, return the original request.
 * A zero request returns immediately. Does not set errno. */
unsigned sleep(unsigned seconds);

#ifdef __cplusplus
}
#endif

#endif
