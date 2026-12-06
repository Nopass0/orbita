#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <locale.h>
#include <stdio.h>
#include <string.h>
#include "locale-fields.h"

static const int ref_categories[] = {LC_ALL, LC_COLLATE, LC_CTYPE, LC_MONETARY, LC_NUMERIC, LC_TIME};

/* Include a separate SDK layout after capturing the host constants. */
#undef LC_ALL
#undef LC_COLLATE
#undef LC_CTYPE
#undef LC_MONETARY
#undef LC_NUMERIC
#undef LC_TIME
#define lconv orb_test_lconv
#define localeconv orb_test_localeconv
#define setlocale orb_test_setlocale
#include "../../sdk/c/include/locale.h"
#undef setlocale
#undef localeconv
#undef lconv

int main(void) {
    const int sdk_categories[] = {LC_ALL, LC_COLLATE, LC_CTYPE, LC_MONETARY, LC_NUMERIC, LC_TIME};
    const char *rejected[] = {"c", "C.UTF-8", "C ", "CC", "ru_RU.UTF-8", "C;LC_TIME=C"};
    for (size_t i = 0; i < sizeof sdk_categories / sizeof sdk_categories[0]; ++i) {
        const int cat = sdk_categories[i];
        assert(setlocale(ref_categories[i], "C"));
        const char *want = setlocale(ref_categories[i], NULL);
        assert(want && strcmp(want, "C") == 0);
        errno = ERANGE;
        const char *got = orb_test_setlocale(cat, NULL);
        assert(got && strcmp(got, want) == 0);
        assert(strcmp(orb_test_setlocale(cat, "C"), want) == 0);
        assert(strcmp(orb_test_setlocale(cat, ""), want) == 0);
        for (size_t j = 0; j < sizeof rejected / sizeof rejected[0]; ++j) {
            assert(orb_test_setlocale(cat, rejected[j]) == NULL);
            assert(strcmp(orb_test_setlocale(cat, NULL), want) == 0);
        }
        assert(errno == ERANGE);
    }
    for (int cat = -8; cat < 10; ++cat) {
        int supported = 0;
        for (size_t i = 0; i < sizeof sdk_categories / sizeof sdk_categories[0]; ++i)
            supported |= cat == sdk_categories[i];
        if (!supported)
            assert(!orb_test_setlocale(cat, NULL) && !orb_test_setlocale(cat, "C"));
    }

    const struct lconv *ref = localeconv();
    errno = ERANGE;
    const struct orb_test_lconv *sdk = orb_test_localeconv();
    assert(ref && sdk);
    assert(strcmp(sdk->decimal_point, ".") == 0 && strcmp(sdk->decimal_point, ref->decimal_point) == 0);
#define COMPARE_STRING(field) assert(sdk->field[0] == '\0' && strcmp(sdk->field, ref->field) == 0);
    ORB_TEST_LCONV_EMPTY(COMPARE_STRING)
#undef COMPARE_STRING
#define COMPARE_SCALAR(field) assert(sdk->field == CHAR_MAX && sdk->field == ref->field);
    ORB_TEST_LCONV_CHARS(COMPARE_SCALAR)
#undef COMPARE_SCALAR
    assert(errno == ERANGE);
    puts("locale: 24 formatting fields match host C; six categories, native C, invalid inputs and errno checked");
    return 0;
}
