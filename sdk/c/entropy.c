/* Kernel entropy for native C and C++ clients. rand/srand remain separate. */
#include <errno.h>
#include <stdint.h>
#include <sys/random.h>
#include "orbita.h"

extern uint64_t orb_c_random_request(void *output, size_t length, uint64_t version);

#define RANDOM_FILL_V1 UINT64_C(0x4f5242524e470001)
#define RANDOM_MAX 256u

ssize_t getrandom(void *buffer, size_t length, unsigned flags) {
    if ((flags & ~(GRND_NONBLOCK | GRND_RANDOM)) != 0 || length > INT64_MAX) {
        errno = EINVAL;
        return -1;
    }
    if (length != 0 && (buffer == NULL || (uintptr_t)buffer > UINTPTR_MAX - length)) {
        errno = EFAULT;
        return -1;
    }
    size_t done = 0;
    while (done < length) {
        const size_t remaining = length - done;
        const size_t chunk = remaining > RANDOM_MAX ? RANDOM_MAX : remaining;
        const uint64_t reply = orb_c_random_request((unsigned char *)buffer + done,
                                                    chunk, RANDOM_FILL_V1);
        if (reply != RANDOM_FILL_V1) {
            if (done != 0) return (ssize_t)done;
            if (reply == ORB_FS_UNSUPPORTED) errno = ENOSYS;
            else if (reply == ORB_FS_INVALID_ARGUMENT) errno = EFAULT;
            else errno = EIO;
            return -1;
        }
        done += chunk;
    }
    return (ssize_t)done;
}

int getentropy(void *buffer, size_t length) {
    if (length > RANDOM_MAX) {
        errno = EIO;
        return -1;
    }
    return getrandom(buffer, length, 0) == (ssize_t)length ? 0 : -1;
}
