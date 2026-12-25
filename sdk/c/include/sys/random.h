#ifndef ORBITA_SYS_RANDOM_H
#define ORBITA_SYS_RANDOM_H

#include <stddef.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Both supported modes use the kernel CSPRNG, seeded before applications
 * start. No flag permits an unseeded or insecure source. */
#define GRND_NONBLOCK 1u
#define GRND_RANDOM 2u

/* Return initialized bytes, or -1 with errno if no byte was written.
 * Requests above 256 bytes can return a short count. */
ssize_t getrandom(void *buffer, size_t length, unsigned flags);

/* Fill at most 256 bytes completely. Returns 0 or -1 with errno. */
int getentropy(void *buffer, size_t length);

#ifdef __cplusplus
}
#endif

#endif
