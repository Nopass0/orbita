#include "errno.h"
#include "string.h"

/* Standalone builds of individual libc units have no scheduler. ELF guest
 * packages link the strong implementation from threads.c when needed. */
#if defined(__ELF__)
extern int *orb_thread_errno(void) __attribute__((weak));
#endif
static int error_slot;

int *orb_errno_location(void) {
#if defined(__ELF__)
    if (orb_thread_errno) return orb_thread_errno();
#endif
    return &error_slot;
}

char *strerror(int error) {
    switch (error) {
        case 0: return "No error";
        case EPERM: return "Operation not permitted";
        case ENOMEM: return "Out of memory";
        case EIO: return "Input/output error";
        case EFAULT: return "Bad address";
        case EBADF: return "Bad file descriptor";
        case EMFILE: return "Too many open files";
        case EBUSY: return "Device or resource busy";
        case ENOENT: return "File not found";
        case EEXIST: return "File exists";
        case ENOTDIR: return "Not a directory";
        case EISDIR: return "Is a directory";
        case ENAMETOOLONG: return "File name too long";
        case ENOTEMPTY: return "Directory not empty";
        case EINVAL: return "Invalid argument";
        case ESPIPE: return "Illegal seek";
        case EDOM: return "Domain error";
        case ERANGE: return "Out of range";
        case ENOSYS: return "Function not implemented";
        case EOVERFLOW: return "Value too large";
        case EILSEQ: return "Illegal byte sequence";
        case ENOTSUP: return "Operation not supported";
        default: return "Unknown error";
    }
}
