#ifndef ORBITA_TEST_LOCALE_PROBE_H
#define ORBITA_TEST_LOCALE_PROBE_H

#include <errno.h>
#include <limits.h>
#include <locale.h>
#include <string.h>
#include "locale-fields.h"

static int test_c_locale(void) {
    const int categories[] = {LC_ALL, LC_COLLATE, LC_CTYPE, LC_MONETARY, LC_NUMERIC, LC_TIME};
    const int saved = errno;
    errno = ERANGE;
    for (size_t i = 0; i < sizeof categories / sizeof categories[0]; ++i) {
        const int cat = categories[i];
        const char *original = setlocale(cat, NULL);
        const char *minimal = setlocale(cat, "C");
        const char *native = setlocale(cat, "");
        if (!original || strcmp(original, "C") || !minimal || strcmp(minimal, "C") ||
            !native || strcmp(native, "C") || setlocale(cat, "C.UTF-8")) return 0;
    }
    if (setlocale(-1, NULL) || setlocale(999, "C")) return 0;
    const struct lconv *conv = localeconv();
    if (!conv || strcmp(conv->decimal_point, ".") != 0) return 0;
#define CHECK_STRING(field) if (!conv->field || conv->field[0] != '\0') return 0;
    ORB_TEST_LCONV_EMPTY(CHECK_STRING)
#undef CHECK_STRING
#define CHECK_SCALAR(field) if (conv->field != CHAR_MAX) return 0;
    ORB_TEST_LCONV_CHARS(CHECK_SCALAR)
#undef CHECK_SCALAR
    const int ok = errno == ERANGE;
    errno = saved;
    return ok;
}

#endif
