/* The comparison fixtures include SDK headers for types, but their test
 * assertions must terminate the host test, not invoke the guest ABI. Build
 * this file separately without SDK include paths or symbol-renaming flags. */
#include <stdio.h>
#include <stdlib.h>

_Noreturn void orb_assert_fail(const char *expression, const char *file,
                               unsigned int line) {
    fprintf(stderr, "Assertion failed: %s (%s:%u)\n", expression, file, line);
    abort();
}
