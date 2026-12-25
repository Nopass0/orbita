#ifndef ORBITA_FREESTANDING_ERRNO_H
#define ORBITA_FREESTANDING_ERRNO_H

#ifdef __cplusplus
extern "C" {
#endif

/* Orbita C SDK error numbers, not a Linux or POSIX binary ABI. */
#define EPERM 1
#define ENOENT 2
#define ESRCH 3
#define EINTR 4
#define EIO 5
#define EBADF 9
#define ECHILD 10
#define EPIPE 32
#define EACCES 13
#define EFAULT 14
#define EAGAIN 11
#define EWOULDBLOCK EAGAIN
#define ENOTCONN 107
#define ECONNRESET 104
#define ETIMEDOUT 110
#define EMSGSIZE 90
#define ENOTSOCK 88
#define EDESTADDRREQ 89
#define ENOPROTOOPT 92
#define EPROTONOSUPPORT 93
#define EAFNOSUPPORT 97
#define EADDRINUSE 98
#define EADDRNOTAVAIL 99
#define EISCONN 106
#define ECONNREFUSED 111
#define EINPROGRESS 115
#define EALREADY 114
#define ENOMEM 12
#define EEXIST 17
#define ENOTDIR 20
#define EISDIR 21
#define EINVAL 22
#define E2BIG 7
#define ENOEXEC 8
#define EMFILE 24
#define EBUSY 16
#define ENOTEMPTY 39
#define ENAMETOOLONG 36
#define ELOOP 40
#define ESPIPE 29
#define EDOM 33
#define ERANGE 34
#define ENOSYS 38
#define ENOSPC 28
#define EOVERFLOW 75
#define EILSEQ 84
#define ENOTSUP 95

/* Address of the running thread's independent error slot. */
int *orb_errno_location(void);

#define errno (*orb_errno_location())

#ifdef __cplusplus
}
#endif

#endif
