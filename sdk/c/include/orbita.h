#ifndef ORBITA_C_SDK_H
#define ORBITA_C_SDK_H

#include <stddef.h>

/* Write one line of ASCII. bytes must be readable for len bytes.
 * Returns 0 after a successful ABI call; returns -1 without calling the
 * kernel for a null, oversized, or non-ASCII input. */
int orb_stdout_ascii(const char *bytes, size_t len);

/* Application entry implemented by the caller. The returned code is
 * passed to Orbita's EXIT syscall by the SDK runtime. */
int orb_app_main(void);

#endif
