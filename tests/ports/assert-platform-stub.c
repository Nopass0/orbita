/* Host stand-in for the console stderr sink used by assert.c. */
#include <stddef.h>
#include <stdint.h>

__attribute__((weak)) int64_t orb_stderr_write(const void *bytes, size_t length) {
    (void)bytes;
    return (int64_t)length;
}
