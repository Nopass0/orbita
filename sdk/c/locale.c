#include <limits.h>
#include "locale.h"

static char minimal_locale[] = "C";
static char decimal_separator[] = ".";
static char unavailable[] = "";

/* Ordinary C fields are genuine locale data; no shared mutable locale
 * selector is needed because every supported category is always C. */
static struct lconv formatting = {
    .decimal_point = decimal_separator,
    .thousands_sep = unavailable,
    .grouping = unavailable,
    .int_curr_symbol = unavailable,
    .currency_symbol = unavailable,
    .mon_decimal_point = unavailable,
    .mon_thousands_sep = unavailable,
    .mon_grouping = unavailable,
    .positive_sign = unavailable,
    .negative_sign = unavailable,
    .int_frac_digits = CHAR_MAX,
    .frac_digits = CHAR_MAX,
    .p_cs_precedes = CHAR_MAX,
    .p_sep_by_space = CHAR_MAX,
    .n_cs_precedes = CHAR_MAX,
    .n_sep_by_space = CHAR_MAX,
    .p_sign_posn = CHAR_MAX,
    .n_sign_posn = CHAR_MAX,
    .int_p_cs_precedes = CHAR_MAX,
    .int_p_sep_by_space = CHAR_MAX,
    .int_n_cs_precedes = CHAR_MAX,
    .int_n_sep_by_space = CHAR_MAX,
    .int_p_sign_posn = CHAR_MAX,
    .int_n_sign_posn = CHAR_MAX,
};

char *setlocale(int category, const char *locale) {
    switch (category) {
    case LC_ALL: case LC_COLLATE: case LC_CTYPE:
    case LC_MONETARY: case LC_NUMERIC: case LC_TIME:
        break;
    default:
        return NULL;
    }
    if (locale == NULL || locale[0] == '\0' ||
        (locale[0] == 'C' && locale[1] == '\0')) {
        return minimal_locale;
    }
    return NULL;
}

struct lconv *localeconv(void) {
    return &formatting;
}
