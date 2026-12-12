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

typedef int64_t ssize_t;
typedef int64_t off_t;
typedef int32_t pid_t;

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
/* The current single application has the fixed id 1. */
pid_t getpid(void);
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
