#include "ctype.h"
#include "stdio.h"
#include "wctype.h"

/* wctob checks ASCII representability before narrowing. Do not reduce
 * wide values modulo 256, even if their low byte is a valid letter. */
#define DEFINE_CLASSIFIER(name)           \
    int isw##name(wint_t wc) {            \
        const int byte = wctob(wc);       \
        return byte != EOF && is##name(byte); \
    }

DEFINE_CLASSIFIER(alnum)
DEFINE_CLASSIFIER(alpha)
DEFINE_CLASSIFIER(blank)
DEFINE_CLASSIFIER(cntrl)
DEFINE_CLASSIFIER(digit)
DEFINE_CLASSIFIER(graph)
DEFINE_CLASSIFIER(lower)
DEFINE_CLASSIFIER(print)
DEFINE_CLASSIFIER(punct)
DEFINE_CLASSIFIER(space)
DEFINE_CLASSIFIER(upper)
DEFINE_CLASSIFIER(xdigit)
#undef DEFINE_CLASSIFIER

wint_t towlower(wint_t wc) {
    const int byte = wctob(wc);
    return byte == EOF ? wc : (wint_t)tolower(byte);
}

wint_t towupper(wint_t wc) {
    const int byte = wctob(wc);
    return byte == EOF ? wc : (wint_t)toupper(byte);
}
