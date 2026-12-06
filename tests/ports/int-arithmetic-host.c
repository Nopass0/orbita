/* Host differential checks use the host's declarations and keep the SDK's
 * anonymous return struct declarations independent. */
#include <limits.h>
#include <stdlib.h>

typedef struct { int quot, rem; } orb_int_result;
typedef struct { long quot, rem; } orb_long_result;
typedef struct { long long quot, rem; } orb_ll_result;

extern int orb_test_abs(int);
extern long orb_test_labs(long);
extern long long orb_test_llabs(long long);
extern orb_int_result orb_test_div(int, int);
extern orb_long_result orb_test_ldiv(long, long);
extern orb_ll_result orb_test_lldiv(long long, long long);

#define CHECK_PAIR(TYPE, HOST_RESULT, SDK_RESULT, FN, X, Y) do { \
    const HOST_RESULT host = FN((TYPE)(X), (TYPE)(Y)); \
    const SDK_RESULT sdk = orb_test_##FN((TYPE)(X), (TYPE)(Y)); \
    if (sdk.quot != host.quot || sdk.rem != host.rem) return 1; \
} while (0)

#define CHECK_LIMITS(TYPE, MIN, MAX, HOST_RESULT, SDK_RESULT, MAG, FN) do { \
    const TYPE values[] = {MIN, MIN + 1, -129, -1, 0, 1, 2, 129, MAX - 1, MAX}; \
    for (size_t i = 0; i < sizeof values / sizeof values[0]; ++i) { \
        const TYPE x = values[i]; \
        if (x != MIN && orb_test_##MAG(x) != MAG(x)) return 2; \
        for (size_t j = 0; j < sizeof values / sizeof values[0]; ++j) { \
            const TYPE y = values[j]; \
            if (y == 0 || (x == MIN && y == -1)) continue; \
            CHECK_PAIR(TYPE, HOST_RESULT, SDK_RESULT, FN, x, y); \
        } \
    } \
} while (0)

int main(void) {
    for (int x = -128; x <= 128; ++x) {
        if (orb_test_abs(x) != abs(x) || orb_test_labs(x) != labs(x) ||
            orb_test_llabs(x) != llabs(x)) return 2;
        for (int y = -128; y <= 128; ++y) {
            if (y == 0) continue;
            CHECK_PAIR(int, div_t, orb_int_result, div, x, y);
            CHECK_PAIR(long, ldiv_t, orb_long_result, ldiv, x, y);
            CHECK_PAIR(long long, lldiv_t, orb_ll_result, lldiv, x, y);
        }
    }
    CHECK_LIMITS(int, INT_MIN, INT_MAX, div_t, orb_int_result, abs, div);
    CHECK_LIMITS(long, LONG_MIN, LONG_MAX, ldiv_t, orb_long_result, labs, ldiv);
    CHECK_LIMITS(long long, LLONG_MIN, LLONG_MAX, lldiv_t, orb_ll_result, llabs, lldiv);
    return 0;
}
