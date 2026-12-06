#include "ctype.h"
#include "stdio.h"
#include "string.h"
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

/* Encode only SDK-owned tokens. Classification and transformation occupy
 * disjoint ranges; none is a pointer or a locale-dependent host handle. */
#define EACH_CLASS(X) \
    X(alnum) X(alpha) X(blank) X(cntrl) X(digit) X(graph) \
    X(lower) X(print) X(punct) X(space) X(upper) X(xdigit)

enum {
    InvalidClass = 0,
#define CLASS_ID(name) Class_##name,
    EACH_CLASS(CLASS_ID)
#undef CLASS_ID
    TransformLower = 128,
    TransformUpper
};

wctype_t wctype(const char *property) {
    if (property == NULL) return InvalidClass;
#define LOOKUP_CLASS(name) if (strcmp(property, #name) == 0) return Class_##name;
    EACH_CLASS(LOOKUP_CLASS)
#undef LOOKUP_CLASS
    return InvalidClass;
}

int iswctype(wint_t wc, wctype_t desc) {
    switch (desc) {
#define MATCH_CLASS(name) case Class_##name: return isw##name(wc);
    EACH_CLASS(MATCH_CLASS)
#undef MATCH_CLASS
    default: return 0;
    }
}
#undef EACH_CLASS

wctrans_t wctrans(const char *property) {
    if (property == NULL) return 0;
    if (strcmp(property, "tolower") == 0) return TransformLower;
    if (strcmp(property, "toupper") == 0) return TransformUpper;
    return 0;
}

wint_t towctrans(wint_t wc, wctrans_t desc) {
    switch (desc) {
    case TransformLower: return towlower(wc);
    case TransformUpper: return towupper(wc);
    default: return wc;
    }
}
