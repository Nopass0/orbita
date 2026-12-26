/* Build with the freestanding C headers, strtoint.c and errno.c. */
#include <errno.h>
#include <limits.h>
#include <stdlib.h>

int main(void) {
    const char none[] = "\t +x";
    const char prefix[] = "-0X!4";
    const char octal[] = "  +0778";
    const char minimum[] = "-9223372036854775808!";
    const char below[] = "-922337203685477580899999abc";
    const char overflow[] = "18446744073709551616001?";
    const char unsigned_max[] = "18446744073709551615?";
    const char above[] = "9223372036854775808x";
    char *end;
    errno = EDOM;
    if (strtol(none, &end, 10) != 0 || end != none || errno != EDOM) return 1;
    if (strtol(prefix, &end, 0) != 0 || end != prefix + 2 || errno != EDOM) return 2;
    if (strtol(octal, &end, 0) != 63 || *end != '8' || errno != EDOM) return 3;
    if (strtol(" -0x2a!", &end, 0) != -42 || *end != '!' || errno != EDOM) return 4;
    if (strtoll(minimum, &end, 10) != LLONG_MIN || *end != '!' || errno != EDOM) return 5;
    if (strtoll(below, &end, 10) != LLONG_MIN || *end != 'a' || errno != ERANGE) return 6;
    if (strtoll(above, &end, 10) != LLONG_MAX || *end != 'x' || errno != ERANGE) return 7;
    if (strtoull(overflow, &end, 10) != ULLONG_MAX || *end != '?' || errno != ERANGE) return 8;
    errno = 0;
    if (strtoull(unsigned_max, &end, 10) != ULLONG_MAX || *end != '?' || errno != 0) return 9;
    if (strtoul("-1", &end, 10) != ULONG_MAX || *end != 0 || errno != 0) return 10;
    if (strtol(none, &end, 37) != 0 || end != none || errno != EINVAL) return 11;
    errno = 0;
    if (strtol("0b11", &end, 0) != 0 || *end != 'b' || errno != 0) return 12;
    const char digits[] = "0123456789abcdefghijklmnopqrstuvwxyz";
    for (int base = 2; base <= 36; ++base) {
        const char last[] = {digits[base - 1], digits[base - 1], '!', 0};
        if (strtoul(last, &end, base) != (unsigned long)base * base - 1 ||
            *end != '!' || errno != 0) return 13;
    }
    return 0;
}
