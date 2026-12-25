#ifndef ORBITA_TEST_LOCALE_FIELDS_H
#define ORBITA_TEST_LOCALE_FIELDS_H

/* All 24 standard fields. The test expands these against both C layouts. */
#define ORB_TEST_LCONV_EMPTY(X) \
    X(thousands_sep) X(grouping) X(int_curr_symbol) X(currency_symbol) \
    X(mon_decimal_point) X(mon_thousands_sep) X(mon_grouping) \
    X(positive_sign) X(negative_sign)
#define ORB_TEST_LCONV_CHARS(X) \
    X(int_frac_digits) X(frac_digits) X(p_cs_precedes) X(p_sep_by_space) \
    X(n_cs_precedes) X(n_sep_by_space) X(p_sign_posn) X(n_sign_posn) \
    X(int_p_cs_precedes) X(int_p_sep_by_space) X(int_n_cs_precedes) \
    X(int_n_sep_by_space) X(int_p_sign_posn) X(int_n_sign_posn)

#endif
