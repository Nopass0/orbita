#include <ctype.h>
#include <limits.h>
#include <locale.h>
#include <stdio.h>

#define PREDICATES(X) \
    X(isalnum) X(isalpha) X(isblank) X(iscntrl) X(isdigit) X(isgraph) \
    X(islower) X(isprint) X(ispunct) X(isspace) X(isupper) X(isxdigit)
#define DECLARE(name) int orb_test_##name(int);
PREDICATES(DECLARE)
DECLARE(tolower)
DECLARE(toupper)
#undef DECLARE

int main(void) {
    if (setlocale(LC_CTYPE, "C") == NULL) return 1;
    for (int c = EOF; c <= UCHAR_MAX; ++c) {
#define CLASSIFY(name) \
        if (!!orb_test_##name(c) != !!name(c)) { \
            fprintf(stderr, "%s differs for %d\n", #name, c); \
            return 2; \
        }
        PREDICATES(CLASSIFY)
#undef CLASSIFY
        if (orb_test_tolower(c) != tolower(c) || orb_test_toupper(c) != toupper(c)) {
            fprintf(stderr, "case conversion differs for %d\n", c);
            return 3;
        }
    }
    /* The host contract excludes these; check Orbita's documented behavior
     * against constants only (not host libc with undefined input). */
    const int outside[] = {INT_MIN, -257, -2, 256, 321, INT_MAX};
    for (size_t i = 0; i < sizeof outside / sizeof *outside; ++i) {
        const int c = outside[i];
#define ZERO(name) if (orb_test_##name(c)) return 4;
        PREDICATES(ZERO)
#undef ZERO
        if (orb_test_tolower(c) != c || orb_test_toupper(c) != c) return 5;
    }
    printf("ctype: %d C-locale comparisons, %zu out-of-domain cases\n",
           14 * (UCHAR_MAX + 2), sizeof outside / sizeof *outside);
}
