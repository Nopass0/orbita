/* POSIX fnmatch for the freestanding Orbita C SDK.
 *
 * The matcher is recursive with single-star backtracking. Patterns are
 * ASCII-only: bracket classes use the fixed C locale and FNM_CASEFOLD folds
 * ASCII letters. */
#include <fnmatch.h>
#include <string.h>

static int fold(int byte, int flags) {
    if ((flags & FNM_CASEFOLD) && byte >= 'A' && byte <= 'Z') return byte + ('a' - 'A');
    return byte;
}

static int class_match(const char *name, size_t length, int byte) {
    const int lower = fold(byte, FNM_CASEFOLD);
    if (length == 5 && memcmp(name, "alnum", 5) == 0)
        return (lower >= '0' && lower <= '9') || (lower >= 'a' && lower <= 'z');
    if (length == 5 && memcmp(name, "alpha", 5) == 0)
        return lower >= 'a' && lower <= 'z';
    if (length == 5 && memcmp(name, "blank", 5) == 0)
        return byte == ' ' || byte == '\t';
    if (length == 5 && memcmp(name, "cntrl", 5) == 0)
        return (byte >= 0 && byte < 0x20) || byte == 0x7f;
    if (length == 5 && memcmp(name, "digit", 5) == 0)
        return lower >= '0' && lower <= '9';
    if (length == 5 && memcmp(name, "graph", 5) == 0)
        return byte > 0x20 && byte < 0x7f;
    if (length == 5 && memcmp(name, "lower", 5) == 0)
        return byte >= 'a' && byte <= 'z';
    if (length == 5 && memcmp(name, "print", 5) == 0)
        return byte >= 0x20 && byte < 0x7f;
    if (length == 5 && memcmp(name, "punct", 5) == 0)
        return byte > 0x20 && byte < 0x7f && !(lower >= '0' && lower <= '9') &&
               !(lower >= 'a' && lower <= 'z');
    if (length == 5 && memcmp(name, "space", 5) == 0)
        return byte == ' ' || (byte >= '\t' && byte <= '\r');
    if (length == 5 && memcmp(name, "upper", 5) == 0)
        return byte >= 'A' && byte <= 'Z';
    if (length == 6 && memcmp(name, "xdigit", 6) == 0)
        return (lower >= '0' && lower <= '9') || (lower >= 'a' && lower <= 'f');
    return 0;
}

/* Match one bracket expression. `pattern` points at '['. Returns the
 * position after ']' and sets *matched, or NULL when the '[' is literal. */
static const char *bracket(const char *pattern, int byte, int flags, int *matched) {
    const char *cursor = pattern + 1;
    int negate = 0;
    if (*cursor == '!' || *cursor == '^') {
        negate = 1;
        ++cursor;
    }
    int any = 0;
    int first = 1;
    while (*cursor != '\0' && (*cursor != ']' || first)) {
        first = 0;
        if (cursor[0] == '[' && cursor[1] == ':') {
            const char *name = cursor + 2;
            const char *end = name;
            while (end[0] != '\0' && !(end[0] == ':' && end[1] == ']')) ++end;
            if (end[0] == ':' && end[1] == ']') {
                if (class_match(name, (size_t)(end - name), byte)) any = 1;
                cursor = end + 2;
                continue;
            }
        }
        int low = (unsigned char)*cursor;
        if (low == '\\' && !(flags & FNM_NOESCAPE) && cursor[1] != '\0') {
            low = (unsigned char)*++cursor;
        }
        ++cursor;
        int high = low;
        if (*cursor == '-' && cursor[1] != '\0' && cursor[1] != ']') {
            high = (unsigned char)cursor[1];
            if (high == '\\' && !(flags & FNM_NOESCAPE) && cursor[2] != '\0') {
                high = (unsigned char)cursor[2];
                cursor += 2;
            } else {
                cursor += 2;
            }
        }
        const int value = fold(byte, flags);
        int lo = fold(low, flags);
        int hi = fold(high, flags);
        if (lo > hi) {
            const int swap = lo;
            lo = hi;
            hi = swap;
        }
        if (value >= lo && value <= hi) any = 1;
    }
    if (*cursor != ']') return NULL;
    *matched = negate ? !any : any;
    return cursor + 1;
}

static int match(const char *pattern, const char *string, const char *start, int flags) {
    for (;;) {
        if (*pattern == '\0') {
            if (*string == '\0') return 1;
            if ((flags & FNM_LEADING_DIR) && *string == '/') return 1;
            return 0;
        }
        if (*pattern == '*') {
            while (*pattern == '*') ++pattern;
            if (*pattern == '\0') {
                if ((flags & FNM_PERIOD) && *string == '.' &&
                    (string == start ||
                     ((flags & FNM_PATHNAME) && string[-1] == '/'))) {
                    return 0;
                }
                if (flags & FNM_PATHNAME) {
                    const char *cursor = string;
                    while (*cursor != '\0') {
                        if (*cursor == '/') return 0;
                        ++cursor;
                    }
                }
                return 1;
            }
            const char *cursor = string;
            for (;;) {
                if (match(pattern, cursor, start, flags)) return 1;
                if (*cursor == '\0') return 0;
                if ((flags & FNM_PATHNAME) && *cursor == '/') return 0;
                ++cursor;
            }
        }
        if (*string == '\0') return 0;
        const int component_start = string == start ||
                                    ((flags & FNM_PATHNAME) && string[-1] == '/');
        if ((flags & FNM_PERIOD) && component_start && *string == '.' && *pattern != '.') {
            return 0;
        }
        if (*pattern == '?') {
            if ((flags & FNM_PATHNAME) && *string == '/') return 0;
            ++pattern;
            ++string;
            continue;
        }
        if (*pattern == '[') {
            int matched = 0;
            const char *next = bracket(pattern, *string, flags, &matched);
            if (next != NULL) {
                if (!matched) return 0;
                if ((flags & FNM_PATHNAME) && *string == '/') return 0;
                pattern = next;
                ++string;
                continue;
            }
        }
        int literal = (unsigned char)*pattern;
        if (literal == '\\' && !(flags & FNM_NOESCAPE) && pattern[1] != '\0') {
            literal = (unsigned char)pattern[1];
            pattern += 2;
        } else {
            ++pattern;
        }
        if (fold(literal, flags) != fold((unsigned char)*string, flags)) return 0;
        ++string;
    }
}

int fnmatch(const char *pattern, const char *string, int flags) {
    if (pattern == NULL || string == NULL) return FNM_NOMATCH;
    return match(pattern, string, string, flags) ? 0 : FNM_NOMATCH;
}
