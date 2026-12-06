#ifndef ORBITA_FREESTANDING_INTTYPES_H
#define ORBITA_FREESTANDING_INTTYPES_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Greatest-width integers from the compiler's freestanding <stdint.h>.
 * The current SDK implements these four narrow-character operations only:
 * wide-character conversions and the PRI and SCN format macros are omitted. */
typedef struct { intmax_t quot, rem; } imaxdiv_t;

/* Requires a representable absolute value (not INTMAX_MIN on this target). */
intmax_t imaxabs(intmax_t value);

/* Requires a nonzero denominator and representable quotient. The remainder
 * is zero or has the sign of the numerator. */
imaxdiv_t imaxdiv(intmax_t numerator, intmax_t denominator);

/* Same C-locale syntax, end-pointer rules and errno policy as strtoll/strtoull.
 * The signed and unsigned bounds here come from INTMAX_MIN, INTMAX_MAX and UINTMAX_MAX. */
intmax_t strtoimax(const char *input, char **end, int base);
uintmax_t strtoumax(const char *input, char **end, int base);

#ifdef __cplusplus
}
#endif

#endif
