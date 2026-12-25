#ifndef ORBITA_PORT_STDIO_FORMAT_PROBE
#define ORBITA_PORT_STDIO_FORMAT_PROBE
#include "errno.h"
#include "stdio.h"
#include "string.h"
#include <limits.h>

static int orb_format_from_list(char *buffer, size_t capacity, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int length = vsnprintf(buffer, capacity, format, args);
    va_end(args);
    return length;
}

/* Run independently in C11 and C++17 ring-3 packages. */
static int orb_test_format(const char *marker) {
    char result[48];
    const char expected[] = "-000073|0X2A|abc  |%|42";
    errno = EDOM;
    int n = orb_format_from_list(result, sizeof result, "%+07d|%#X|%-5.3s|%%|%zu",
                                 -73, 42u, "abcdef", (size_t)42);
    if (n != (int)sizeof expected - 1 || strcmp(result, expected) != 0 || errno != EDOM)
        return 96;
    char small[7] = {'?','?','?','?','?','?','?'};
    if (snprintf(small, 5, "%lld", LLONG_MIN) != 20 ||
        memcmp(small, "-922\0??", sizeof small) != 0 ||
        snprintf(NULL, 0, "%#o", 8u) != 3) return 97;
    if (snprintf(small, 5, "%*d!", INT_MAX, 1) != -1 || errno != ERANGE || small[0] ||
        snprintf(small, 5, "%p%n", (void *)0, &n) != 3 || n != 3 || strcmp(small, "0x0")) return 98;
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 99;
}
#endif
