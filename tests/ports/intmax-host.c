#include <assert.h>
#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>

intmax_t orb_test_strtoimax(const char *, char **, int);
uintmax_t orb_test_strtoumax(const char *, char **, int);
intmax_t orb_test_imaxabs(intmax_t);
imaxdiv_t orb_test_imaxdiv(intmax_t, intmax_t);
int orb_test_atoi(const char *);
long orb_test_atol(const char *);
long long orb_test_atoll(const char *);

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static void check_parsing(const char *value, int base) {
    char *reference;
    char *actual;
    errno = EDOM;
    intmax_t s = strtoimax(value, &reference, base);
    error_slot = EDOM;
    assert(orb_test_strtoimax(value, &actual, base) == s &&
           actual == reference && error_slot == errno);
    errno = EDOM;
    uintmax_t u = strtoumax(value, &reference, base);
    error_slot = EDOM;
    assert(orb_test_strtoumax(value, &actual, base) == u &&
           actual == reference && error_slot == errno);
}

static unsigned compare_shorthand_decimal(void) {
    unsigned cases = 0;
    uint32_t state = UINT32_C(0x68fd312a);
    char input[80];
    for (unsigned i = 0; i < 4096; ++i) {
        state = state * UINT32_C(1664525) + UINT32_C(1013904223);
        const int n = (int)(state % UINT32_C(2000000001)) - 1000000000;
        snprintf(input, sizeof input, " \t%+d_tail", n);
        error_slot = EDOM;
        assert(orb_test_atoi(input) == atoi(input) && error_slot == EDOM);
        assert(orb_test_atol(input) == atol(input) && error_slot == EDOM);
        assert(orb_test_atoll(input) == atoll(input) && error_slot == EDOM);
        cases += 3;
    }

    /* Exercise each distinct result width without out-of-range host calls. */
    snprintf(input, sizeof input, "%d;", INT_MIN);
    assert(orb_test_atoi(input) == atoi(input) && error_slot == EDOM);
    snprintf(input, sizeof input, "%ld;", LONG_MAX);
    assert(orb_test_atol(input) == atol(input) && error_slot == EDOM);
    snprintf(input, sizeof input, "%lld;", LLONG_MIN);
    assert(orb_test_atoll(input) == atoll(input) && error_slot == EDOM);
    assert(orb_test_atoi("  +x") == 0 && error_slot == EDOM);
    assert(orb_test_atoi("  -0x42") == 0 && error_slot == EDOM);

    snprintf(input, sizeof input, "%ju", (uintmax_t)INT_MAX + 1);
    assert(orb_test_atoi(input) == INT_MAX && error_slot == ERANGE);
    error_slot = EDOM;
    snprintf(input, sizeof input, "%ld0", LONG_MIN);
    assert(orb_test_atol(input) == LONG_MIN && error_slot == ERANGE);
    error_slot = EDOM;
    snprintf(input, sizeof input, "%lld0", LLONG_MAX);
    assert(orb_test_atoll(input) == LLONG_MAX && error_slot == ERANGE);
    return cases + 3;
}

int main(void) {
    const char *fixtures[] = {
        "", " \t\v\f\r\n", "+", " -x", "0x?", "-0778!", "0XfFz", "z!",
        "+000", "-1", "-9223372036854775808!", "-9223372036854775809!",
        "9223372036854775807!", "9223372036854775808!", "18446744073709551615!",
        "18446744073709551616!", "-18446744073709551616!", "ZZZZZZZZZZZZZZZZZZZZZZ?"
    };
    unsigned cases = 0;
    for (int base = 0; base <= 36; ++base) {
        if (base == 1) continue;
        for (size_t i = 0; i < sizeof fixtures / sizeof *fixtures; ++i) {
            check_parsing(fixtures[i], base);
            cases += 2;
        }
    }
    uint32_t state = 0x651e1du;
    for (unsigned i = 0; i < 1024; ++i) {
        char value[49];
        const int base = 2 + (int)(i % 35);
        const char digits[] = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        value[0] = ' ';
        value[1] = i % 2 ? '+' : '-';
        for (unsigned j = 2; j < 47; ++j) {
            state = state * UINT32_C(1664525) + UINT32_C(1013904223);
            value[j] = digits[(state >> 16) % (unsigned)base];
        }
        value[3 + (i % 44)] = '!';
        value[47] = '?';
        value[48] = 0;
        check_parsing(value, base);
        cases += 2;
    }
    errno = EDOM;
    assert(orb_test_strtoimax("-42", NULL, 10) == -42);
    assert(orb_test_strtoumax("42", NULL, 10) == 42);
    assert(error_slot == EDOM);
    const char invalid[] = "10";
    char *end;
    assert(orb_test_strtoimax(invalid, &end, -1) == 0 && end == invalid && error_slot == EINVAL);
    const intmax_t numbers[] = {INTMAX_MIN, INTMAX_MIN+1, -41, -1, 0, 1, 41, INTMAX_MAX-1, INTMAX_MAX};
    unsigned quotients = 0;
    for (size_t a = 0; a < sizeof numbers / sizeof *numbers; ++a) {
        const intmax_t num = numbers[a];
        if (num != INTMAX_MIN) assert(orb_test_imaxabs(num) == imaxabs(num));
        for (size_t b = 0; b < sizeof numbers / sizeof *numbers; ++b) {
            const intmax_t den = numbers[b];
            if (!den || (num == INTMAX_MIN && den == -1)) continue;
            const imaxdiv_t lhs = orb_test_imaxdiv(num, den), rhs = imaxdiv(num, den);
            assert(lhs.quot == rhs.quot && lhs.rem == rhs.rem);
            ++quotients;
        }
    }
    printf("stdlib shorthand decimal: %u host comparisons plus SDK error checks\n", compare_shorthand_decimal());
    printf("inttypes: %u parsing and %u exact quotient/remainder comparisons\n", cases, quotients);
}
