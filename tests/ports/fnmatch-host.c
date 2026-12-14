/* Host check of the POSIX fnmatch subset. */
#include <assert.h>
#include <fnmatch.h>
#include <string.h>

static int matches(const char *pattern, const char *string, int flags) {
    return fnmatch(pattern, string, flags) == 0;
}

int main(void) {
    assert(matches("abc", "abc", 0));
    assert(!matches("abc", "abd", 0));
    assert(matches("a?c", "abc", 0));
    assert(!matches("a?c", "ac", 0));
    assert(matches("*.txt", "notes.txt", 0));
    assert(!matches("*.txt", "notes.txt.bak", 0));
    assert(matches("*", "", 0));
    assert(matches("a*b*c", "axxbyyc", 0));
    assert(matches("a*b*c", "abc", 0));
    assert(!matches("a*b*c", "abx", 0));

    assert(matches("[abc]", "b", 0));
    assert(!matches("[abc]", "d", 0));
    assert(matches("[a-c]x", "bx", 0));
    assert(matches("[!a-c]x", "dx", 0));
    assert(!matches("[!a-c]x", "ax", 0));
    assert(matches("[]]", "]", 0));
    assert(matches("[[:digit:]]", "7", 0));
    assert(!matches("[[:digit:]]", "x", 0));
    assert(matches("[[:alpha:][:digit:]]", "q", 0));
    assert(matches("[[:upper:]]", "Q", 0));
    assert(!matches("[[:upper:]]", "q", 0));

    assert(matches("a\\*b", "a*b", 0));
    assert(!matches("a\\*b", "axb", 0));
    assert(matches("a\\*b", "a\\*b", FNM_NOESCAPE));

    assert(matches("src/*.c", "src/main.c", FNM_PATHNAME));
    assert(!matches("src/*.c", "src/sub/main.c", FNM_PATHNAME));
    assert(matches("src/*.c", "src/sub/main.c", 0));
    assert(!matches("a?c", "a/c", FNM_PATHNAME));

    assert(!matches("*", ".hidden", FNM_PERIOD));
    assert(matches(".*", ".hidden", FNM_PERIOD));
    assert(matches("a*", "abc", FNM_PERIOD));
    assert(!matches("a/*", "a/.hidden", FNM_PERIOD | FNM_PATHNAME));
    assert(matches("a/.*", "a/.hidden", FNM_PERIOD | FNM_PATHNAME));

    assert(matches("dir", "dir/sub/file", FNM_LEADING_DIR));
    assert(!matches("dir", "dirty", FNM_LEADING_DIR));

    assert(matches("README", "readme", FNM_CASEFOLD));
    assert(!matches("README", "readme", 0));
    assert(matches("[a-z]", "Q", FNM_CASEFOLD));

    assert(fnmatch(0, "x", 0) == FNM_NOMATCH);
    assert(fnmatch("x", 0, 0) == FNM_NOMATCH);
    return 0;
}
