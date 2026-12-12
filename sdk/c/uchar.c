/* UTF-16/UTF-32 conversions in the fixed ASCII C locale. */
#include "uchar.h"
#include "wchar.h"
#include "errno.h"

size_t mbrtoc16(char16_t *out, const char *input, size_t count, mbstate_t *state) {
    wchar_t wide = 0;
    const size_t result = mbrtowc(&wide, input, count, state);
    if (result == (size_t)-1 || result == (size_t)-2) return result;
    if (out != NULL) *out = (char16_t)wide;
    return result;
}

size_t mbrtoc32(char32_t *out, const char *input, size_t count, mbstate_t *state) {
    wchar_t wide = 0;
    const size_t result = mbrtowc(&wide, input, count, state);
    if (result == (size_t)-1 || result == (size_t)-2) return result;
    if (out != NULL) *out = (char32_t)wide;
    return result;
}

size_t c16rtomb(char *out, char16_t value, mbstate_t *state) {
    return wcrtomb(out, (wchar_t)value, state);
}

size_t c32rtomb(char *out, char32_t value, mbstate_t *state) {
    return wcrtomb(out, (wchar_t)value, state);
}
