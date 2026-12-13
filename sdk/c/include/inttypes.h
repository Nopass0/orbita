#ifndef ORBITA_FREESTANDING_INTTYPES_H
#define ORBITA_FREESTANDING_INTTYPES_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Greatest-width integers from the compiler's freestanding <stdint.h>. */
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

/* Wide-code-unit versions use the same fixed C-locale grammar as wcstoll.
 * Return the first unconsumed position through end, when supplied. */
intmax_t wcstoimax(const wchar_t *input, wchar_t **end, int base);
uintmax_t wcstoumax(const wchar_t *input, wchar_t **end, int base);

/* Format macros.
 *
 * The length modifier follows the actual type behind each fixed-width
 * typedef on this compiler, not a fixed guess:
 *   - 8-bit values are passed as promoted int, so printf needs no modifier
 *     while scanf still writes a `char` and needs `hh`.
 *   - 16/32/64-bit and intmax modifiers are selected from the compiler's
 *     object sizes. The Orbita guest (x86-64 LP64) gets `l` for 64-bit
 *     values; the Windows host check (LLP64) gets `ll`.
 *   - int_fast8_t is `signed char` and int_fast16_t is `short` on the
 *     clang x86-64 targets this SDK supports; the FAST macros alias the
 *     corresponding LEAST/exact widths.
 */
#if defined(__SIZEOF_SHORT__) && __SIZEOF_SHORT__ == 2
#define ORBITA_PRI16 "h"
#define ORBITA_SCN16 "h"
#elif defined(__SIZEOF_INT__) && __SIZEOF_INT__ == 2
#define ORBITA_PRI16 ""
#define ORBITA_SCN16 ""
#else
#error "inttypes.h: unsupported 16-bit integer layout"
#endif

#if defined(__SIZEOF_INT__) && __SIZEOF_INT__ == 4
#define ORBITA_PRI32 ""
#define ORBITA_SCN32 ""
#elif defined(__SIZEOF_LONG__) && __SIZEOF_LONG__ == 4
#define ORBITA_PRI32 "l"
#define ORBITA_SCN32 "l"
#else
#define ORBITA_PRI32 "ll"
#define ORBITA_SCN32 "ll"
#endif

#if defined(__SIZEOF_LONG__) && __SIZEOF_LONG__ >= 8
#define ORBITA_PRI64 "l"
#define ORBITA_SCN64 "l"
#else
#define ORBITA_PRI64 "ll"
#define ORBITA_SCN64 "ll"
#endif

#if defined(__SIZEOF_POINTER__) && __SIZEOF_POINTER__ >= 8
#define ORBITA_PRIPTR ORBITA_PRI64
#define ORBITA_SCNPTR ORBITA_SCN64
#else
#define ORBITA_PRIPTR ORBITA_PRI32
#define ORBITA_SCNPTR ORBITA_SCN32
#endif

#define PRId8 "d"
#define PRIi8 "i"
#define PRIo8 "o"
#define PRIu8 "u"
#define PRIx8 "x"
#define PRIX8 "X"
#define PRId16 ORBITA_PRI16 "d"
#define PRIi16 ORBITA_PRI16 "i"
#define PRIo16 ORBITA_PRI16 "o"
#define PRIu16 ORBITA_PRI16 "u"
#define PRIx16 ORBITA_PRI16 "x"
#define PRIX16 ORBITA_PRI16 "X"
#define PRId32 ORBITA_PRI32 "d"
#define PRIi32 ORBITA_PRI32 "i"
#define PRIo32 ORBITA_PRI32 "o"
#define PRIu32 ORBITA_PRI32 "u"
#define PRIx32 ORBITA_PRI32 "x"
#define PRIX32 ORBITA_PRI32 "X"
#define PRId64 ORBITA_PRI64 "d"
#define PRIi64 ORBITA_PRI64 "i"
#define PRIo64 ORBITA_PRI64 "o"
#define PRIu64 ORBITA_PRI64 "u"
#define PRIx64 ORBITA_PRI64 "x"
#define PRIX64 ORBITA_PRI64 "X"

#define PRIdLEAST8 PRId8
#define PRIiLEAST8 PRIi8
#define PRIoLEAST8 PRIo8
#define PRIuLEAST8 PRIu8
#define PRIxLEAST8 PRIx8
#define PRIXLEAST8 PRIX8
#define PRIdLEAST16 PRId16
#define PRIiLEAST16 PRIi16
#define PRIoLEAST16 PRIo16
#define PRIuLEAST16 PRIu16
#define PRIxLEAST16 PRIx16
#define PRIXLEAST16 PRIX16
#define PRIdLEAST32 PRId32
#define PRIiLEAST32 PRIi32
#define PRIoLEAST32 PRIo32
#define PRIuLEAST32 PRIu32
#define PRIxLEAST32 PRIx32
#define PRIXLEAST32 PRIX32
#define PRIdLEAST64 PRId64
#define PRIiLEAST64 PRIi64
#define PRIoLEAST64 PRIo64
#define PRIuLEAST64 PRIu64
#define PRIxLEAST64 PRIx64
#define PRIXLEAST64 PRIX64

#define PRIdFAST8 PRId8
#define PRIiFAST8 PRIi8
#define PRIoFAST8 PRIo8
#define PRIuFAST8 PRIu8
#define PRIxFAST8 PRIx8
#define PRIXFAST8 PRIX8
#define PRIdFAST16 PRId16
#define PRIiFAST16 PRIi16
#define PRIoFAST16 PRIo16
#define PRIuFAST16 PRIu16
#define PRIxFAST16 PRIx16
#define PRIXFAST16 PRIX16
#define PRIdFAST32 PRId32
#define PRIiFAST32 PRIi32
#define PRIoFAST32 PRIo32
#define PRIuFAST32 PRIu32
#define PRIxFAST32 PRIx32
#define PRIXFAST32 PRIX32
#define PRIdFAST64 PRId64
#define PRIiFAST64 PRIi64
#define PRIoFAST64 PRIo64
#define PRIuFAST64 PRIu64
#define PRIxFAST64 PRIx64
#define PRIXFAST64 PRIX64

#define PRIdMAX ORBITA_PRI64 "d"
#define PRIiMAX ORBITA_PRI64 "i"
#define PRIoMAX ORBITA_PRI64 "o"
#define PRIuMAX ORBITA_PRI64 "u"
#define PRIxMAX ORBITA_PRI64 "x"
#define PRIXMAX ORBITA_PRI64 "X"
#define PRIdPTR ORBITA_PRIPTR "d"
#define PRIiPTR ORBITA_PRIPTR "i"
#define PRIoPTR ORBITA_PRIPTR "o"
#define PRIuPTR ORBITA_PRIPTR "u"
#define PRIxPTR ORBITA_PRIPTR "x"
#define PRIXPTR ORBITA_PRIPTR "X"

#define SCNd8 "hhd"
#define SCNi8 "hhi"
#define SCNo8 "hho"
#define SCNu8 "hhu"
#define SCNx8 "hhx"
#define SCNd16 ORBITA_SCN16 "d"
#define SCNi16 ORBITA_SCN16 "i"
#define SCNo16 ORBITA_SCN16 "o"
#define SCNu16 ORBITA_SCN16 "u"
#define SCNx16 ORBITA_SCN16 "x"
#define SCNd32 ORBITA_SCN32 "d"
#define SCNi32 ORBITA_SCN32 "i"
#define SCNo32 ORBITA_SCN32 "o"
#define SCNu32 ORBITA_SCN32 "u"
#define SCNx32 ORBITA_SCN32 "x"
#define SCNd64 ORBITA_SCN64 "d"
#define SCNi64 ORBITA_SCN64 "i"
#define SCNo64 ORBITA_SCN64 "o"
#define SCNu64 ORBITA_SCN64 "u"
#define SCNx64 ORBITA_SCN64 "x"

#define SCNdLEAST8 SCNd8
#define SCNiLEAST8 SCNi8
#define SCNoLEAST8 SCNo8
#define SCNuLEAST8 SCNu8
#define SCNxLEAST8 SCNx8
#define SCNdLEAST16 SCNd16
#define SCNiLEAST16 SCNi16
#define SCNoLEAST16 SCNo16
#define SCNuLEAST16 SCNu16
#define SCNxLEAST16 SCNx16
#define SCNdLEAST32 SCNd32
#define SCNiLEAST32 SCNi32
#define SCNoLEAST32 SCNo32
#define SCNuLEAST32 SCNu32
#define SCNxLEAST32 SCNx32
#define SCNdLEAST64 SCNd64
#define SCNiLEAST64 SCNi64
#define SCNoLEAST64 SCNo64
#define SCNuLEAST64 SCNu64
#define SCNxLEAST64 SCNx64

#define SCNdFAST8 SCNd8
#define SCNiFAST8 SCNi8
#define SCNoFAST8 SCNo8
#define SCNuFAST8 SCNu8
#define SCNxFAST8 SCNx8
#define SCNdFAST16 SCNd16
#define SCNiFAST16 SCNi16
#define SCNoFAST16 SCNo16
#define SCNuFAST16 SCNu16
#define SCNxFAST16 SCNx16
#define SCNdFAST32 SCNd32
#define SCNiFAST32 SCNi32
#define SCNoFAST32 SCNo32
#define SCNuFAST32 SCNu32
#define SCNxFAST32 SCNx32
#define SCNdFAST64 SCNd64
#define SCNiFAST64 SCNi64
#define SCNoFAST64 SCNo64
#define SCNuFAST64 SCNu64
#define SCNxFAST64 SCNx64

#define SCNdMAX ORBITA_SCN64 "d"
#define SCNiMAX ORBITA_SCN64 "i"
#define SCNoMAX ORBITA_SCN64 "o"
#define SCNuMAX ORBITA_SCN64 "u"
#define SCNxMAX ORBITA_SCN64 "x"
#define SCNdPTR ORBITA_SCNPTR "d"
#define SCNiPTR ORBITA_SCNPTR "i"
#define SCNoPTR ORBITA_SCNPTR "o"
#define SCNuPTR ORBITA_SCNPTR "u"
#define SCNxPTR ORBITA_SCNPTR "x"

#ifdef __cplusplus
}
#endif

#endif
