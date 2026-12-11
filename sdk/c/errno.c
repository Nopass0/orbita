#include "errno.h"
#include "string.h"

/* Static storage is private to the loaded program, not the kernel. */
static int error_slot;

int *orb_errno_location(void) {
    return &error_slot;
}

char *strerror(int error) {
    switch (error) {
        case 0: return "No error";
        case ENOMEM: return "Out of memory";
        case EIO: return "Input/output error";
        case EBADF: return "Bad file descriptor";
        case EMFILE: return "Too many open files";
        case ENOENT: return "File not found";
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
