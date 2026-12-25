#ifndef ORBITA_FREESTANDING_UNISTD_H
#define ORBITA_FREESTANDING_UNISTD_H

/* POSIX-style adapters over the Orbita descriptor ABI. Descriptors are the
 * session-local tokens returned by the orb_fd_* functions; this is not a
 * Linux file-descriptor table. */
#include <stddef.h>
#include <stdint.h>
#include <sys/random.h>

#ifdef __cplusplus
extern "C" {
#endif

#include <sys/types.h>

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

/* Create a connected pipe. fds[0] reads, fds[1] writes; both are SDK
 * descriptor tokens. pipe2 accepts 0, O_CLOEXEC (ignored) and O_NONBLOCK. */
int pipe(int fds[2]);
/* Fork the calling process (cooperative scheduler): the child resumes at the
 * same point in a private copy of the address space with return value 0. */
pid_t fork(void);
/* Replace the process image with the Orbita package at path; argv/envp are
 * NUL-terminated arrays copied into the child's startup sections. Keeps pid,
 * parent and identity. Returns -1 with errno on failure. */
int execve(const char *path, char *const argv[], char *const envp[]);
int pipe2(int fds[2], int flags);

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
/* Check access rights to path. F_OK checks existence; R_OK/W_OK/X_OK also
 * check owner/group/other mode bits, access ACL, real uid/gid, root and
 * CAP_DAC_OVERRIDE. Returns 0 or -1 with errno. */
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
/* Change owner/group of the file at path, following a final symlink.
 * Returns 0 or -1 with errno. */
int chown(const char *path, uid_t owner, gid_t group);
/* Like chown, but changes the final symlink itself rather than its target. */
int lchown(const char *path, uid_t owner, gid_t group);
/* The current native launch ID, stable across synchronous child runs. */
pid_t getpid(void);
/* Ring-3 process family. A zero target selects the caller. */
pid_t getppid(void);
pid_t getpgid(pid_t pid);
pid_t getpgrp(void);
int setpgid(pid_t pid, pid_t group);
int setpgrp(void);
pid_t getsid(pid_t pid);
pid_t setsid(void);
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

/* POSIX option scanning. The scanner stops at the first non-option unless
 * optstring starts with '-' (return 1 and put the non-option in optarg).
 * A leading ':' suppresses the "invalid option" message and makes a missing
 * argument return ':' instead of '?'. An option followed by "::" takes an
 * optional argument only when it is attached to the same argv element.
 * getopt_long additionally accepts --name, --name=value and unique prefixes;
 * long-only mode is not implemented and reports end of options. */
extern char *optarg;
extern int optind;
extern int opterr;
extern int optopt;
int getopt(int argc, char *const argv[], const char *optstring);

#define no_argument 0
#define required_argument 1
#define optional_argument 2

struct option {
    const char *name;
    int has_arg;
    int *flag;
    int val;
};

int getopt_long(int argc, char *const argv[], const char *optstring,
                const struct option *long_options, int *long_option_index);
int getopt_long_only(int argc, char *const argv[], const char *optstring,
                     const struct option *long_options, int *long_option_index);

/* Configuration queries. Values describe this SDK/ABI, not Linux: a 4096
 * page, 16 open stdio streams/descriptors, 32768-byte argument sections and
 * a millisecond clock tick. Unknown names return -1 with EINVAL. */
#define _SC_ARG_MAX 0
#define _SC_CHILD_MAX 1
#define _SC_CLK_TCK 2
#define _SC_NGROUPS_MAX 3
#define _SC_OPEN_MAX 4
#define _SC_STREAM_MAX 5
#define _SC_TZNAME_MAX 6
#define _SC_JOB_CONTROL 7
#define _SC_SAVED_IDS 8
#define _SC_VERSION 29
#define _SC_PAGESIZE 30
#define _SC_PAGE_SIZE _SC_PAGESIZE
#define _SC_NPROCESSORS_ONLN 84
#define _SC_PHYS_PAGES 85
#define _SC_AVPHYS_PAGES 86
long sysconf(int name);
int getpagesize(void);

#define _PC_LINK_MAX 0
#define _PC_MAX_CANON 1
#define _PC_MAX_INPUT 2
#define _PC_NAME_MAX 3
#define _PC_PATH_MAX 4
#define _PC_PIPE_BUF 5
#define _PC_CHOWN_RESTRICTED 6
#define _PC_NO_TRUNC 7
#define _PC_VDISABLE 8
long pathconf(const char *path, int name);
long fpathconf(int descriptor, int name);

#ifdef __cplusplus
}
#endif

#endif
