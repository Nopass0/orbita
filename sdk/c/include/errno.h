#ifndef ORBITA_FREESTANDING_ERRNO_H
#define ORBITA_FREESTANDING_ERRNO_H

#ifdef __cplusplus
extern "C" {
#endif

/* Orbita C SDK error numbers, not a Linux or POSIX binary ABI. */
#define ENOMEM 12
#define EIO 5
#define EBADF 9
#define ENOENT 2
#define EINVAL 22
#define EMFILE 24
#define ESPIPE 29
#define EDOM 33
#define ERANGE 34
#define ENOSYS 38
#define EOVERFLOW 75
#define EILSEQ 84
#define ENOTSUP 95

/* Address of the current application's error slot. The current C runtime
 * does not support threads or TLS; this slot is per loaded application. */
int *orb_errno_location(void);

#define errno (*orb_errno_location())

#ifdef __cplusplus
}
#endif

#endif
