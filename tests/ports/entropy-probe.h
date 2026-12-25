#ifndef ORBITA_ENTROPY_PROBE_H
#define ORBITA_ENTROPY_PROBE_H

#include <errno.h>
#include <sys/random.h>
#include <unistd.h>

/* Return 1 for a seeded kernel, 0 for a clean refusal, -1 on failure. */
static int entropy_probe(void) {
    unsigned char output[515];
    for (size_t i = 0; i < sizeof output; ++i) output[i] = 0xa7;
    errno = EDOM;
    if (getrandom(NULL, 0, 0) || getentropy(NULL, 0) || errno != EDOM) return -1;
    if (getentropy(output, 257) != -1 || errno != EIO) return -1;
    if (getrandom(output, 1, 4) != -1 || errno != EINVAL) return -1;
    if (getrandom(NULL, 1, 0) != -1 || errno != EFAULT) return -1;
    errno = EDOM;
    ssize_t n = getrandom(output + 1, 513, GRND_NONBLOCK);
    if (n == -1) {
        const int failure = errno;
        if (failure != EIO && failure != ENOSYS) return -1;
        if (getentropy(output, 1) != -1 || errno != failure) return -1;
        for (size_t i = 0; i < sizeof output; ++i)
            if (output[i] != 0xa7) return -1;
        return 0;
    }
    if (n != 513 || errno != EDOM || output[0] != 0xa7 || output[514] != 0xa7) return -1;
    unsigned char second[256];
    if (getentropy(second, sizeof second) != 0 || errno != EDOM) return -1;
    size_t changed = 0;
    for (size_t i = 0; i < sizeof second; ++i)
        if (output[i + 1] != second[i]) ++changed;
    return changed > 0 ? 1 : -1;
}

#endif
