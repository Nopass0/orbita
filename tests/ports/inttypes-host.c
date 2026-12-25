/* Host check of the <inttypes.h> PRI/SCN modifier families.
 * The macros must name the actual fixed-width type on this compiler, so the
 * same test builds on the LLP64 check host and the LP64 guest. */
#include <assert.h>
#include <inttypes.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* scanf.c also carries the stream entry points; this test only needs the
 * string ones, so the stream hooks stay as unused test stubs. */
FILE *orb_test_stdin;

int orb_test_fgetc(FILE *stream) {
    (void)stream;
    return EOF;
}

int orb_test_ungetc(int byte, FILE *stream) {
    (void)byte;
    (void)stream;
    return EOF;
}

/* vsnprintf references frexpl even when no %Lf conversion is formatted;
 * the macro test never takes that path. */
long double orb_test_frexpl(long double value, int *exponent) {
    *exponent = 0;
    return value;
}

static void round_trip_i64(void) {
    char text[64];
    const int64_t low = INT64_MIN;
    const int64_t high = INT64_MAX;
    assert(snprintf(text, sizeof text, "%" PRId64, low) > 0);
    assert(strcmp(text, "-9223372036854775808") == 0);
    int64_t parsed = 0;
    assert(sscanf(text, "%" SCNd64, &parsed) == 1);
    assert(parsed == low);
    assert(snprintf(text, sizeof text, "%" PRId64, high) > 0);
    assert(sscanf(text, "%" SCNd64, &parsed) == 1);
    assert(parsed == high);
}

static void round_trip_unsigned(void) {
    char text[64];
    const uint64_t value = UINT64_C(0xfedcba9876543210);
    assert(snprintf(text, sizeof text, "%" PRIx64, value) > 0);
    assert(strcmp(text, "fedcba9876543210") == 0);
    uint64_t parsed = 0;
    assert(sscanf(text, "%" SCNx64, &parsed) == 1);
    assert(parsed == value);
    assert(snprintf(text, sizeof text, "%" PRIu8, (unsigned)255) > 0);
    assert(strcmp(text, "255") == 0);
}

static void round_trip_narrow(void) {
    char text[32];
    const int8_t low = INT8_MIN;
    const int16_t mid = INT16_MAX;
    const uint32_t wide = UINT32_MAX;
    assert(snprintf(text, sizeof text, "%" PRId8, (int)low) > 0);
    assert(strcmp(text, "-128") == 0);
    signed char narrow = 0;
    assert(sscanf("-128", "%" SCNd8, &narrow) == 1);
    assert(narrow == low);
    assert(snprintf(text, sizeof text, "%" PRId16, (int)mid) > 0);
    assert(strcmp(text, "32767") == 0);
    short half = 0;
    assert(sscanf("32767", "%" SCNd16, &half) == 1);
    assert(half == mid);
    assert(snprintf(text, sizeof text, "%" PRIX32, wide) > 0);
    assert(strcmp(text, "FFFFFFFF") == 0);
    uint32_t full = 0;
    assert(sscanf(text, "%" SCNx32, &full) == 1);
    assert(full == wide);
}

static void round_trip_wide_aliases(void) {
    char text[64];
    const intmax_t extreme = (intmax_t)-1;
    const uintmax_t mask = UINTMAX_MAX;
    assert(snprintf(text, sizeof text, "%" PRIdMAX, extreme) > 0);
    assert(strcmp(text, "-1") == 0);
    intmax_t parsed = 0;
    assert(sscanf(text, "%" SCNdMAX, &parsed) == 1);
    assert(parsed == extreme);
    assert(snprintf(text, sizeof text, "%" PRIuMAX, mask) > 0);
    uintmax_t unsigned_parsed = 0;
    assert(sscanf(text, "%" SCNuMAX, &unsigned_parsed) == 1);
    assert(unsigned_parsed == mask);
    int fast = 0;
    assert(sscanf("42", "%" SCNdFAST32, &fast) == 1);
    assert(fast == 42);
}

static void round_trip_pointer(void) {
    char text[64];
    int anchor = 0;
    const uintptr_t address = (uintptr_t)&anchor;
    assert(snprintf(text, sizeof text, "%" PRIxPTR, address) > 0);
    uintptr_t parsed = 0;
    assert(sscanf(text, "%" SCNxPTR, &parsed) == 1);
    assert(parsed == address);
}

int main(void) {
    round_trip_i64();
    round_trip_unsigned();
    round_trip_narrow();
    round_trip_wide_aliases();
    round_trip_pointer();
    return 0;
}
