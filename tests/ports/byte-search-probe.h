#ifndef ORBITA_BYTE_SEARCH_PROBE_H
#define ORBITA_BYTE_SEARCH_PROBE_H

static int c_byte_search_probe(void) {
    const unsigned char bytes[] = {1, 255, 0, 2, 255};
    const char *word = "abba";
    char mutable_word[] = "cat";
#ifdef __cplusplus
    static_assert(__is_same(decltype(memrchr(bytes, 0, 5)), const void *));
    static_assert(__is_same(decltype(strchrnul(word, 0)), const char *));
    static_assert(__is_same(decltype(strchrnul(mutable_word, 0)), char *));
#endif
    return memrchr(bytes, -1, sizeof bytes) == bytes + 4 &&
        memrchr(bytes, 511, 4) == bytes + 1 &&
        memrchr(bytes, 0, sizeof bytes) == bytes + 2 &&
        memrchr(bytes + sizeof bytes, 1, 0) == NULL &&
        memrchr(bytes, 7, sizeof bytes) == NULL &&
        strchrnul(word, 'b') == word + 1 &&
        strchrnul(word, 'z') == word + 4 &&
        strchrnul(word, 0) == word + 4 &&
        strchrnul(mutable_word, 't') == mutable_word + 2;
}
static int c_sequence_search_probe(void) {
    const unsigned char hay[] = {3, 0, 2, 0, 2, 0};
    unsigned char writable[] = {1, 0, 2};
    const unsigned char pattern[] = {0, 2, 0};
    const char text[] = "aaaaAbAaB";
    const char accented[] = {(char)0xc0, 'A', 0};
    const char other[] = {(char)0xe0, 'a', 0};
    char label[] = "FooBAR";
#ifdef __cplusplus
    static_assert(__is_same(decltype(memmem(hay, sizeof hay, pattern, sizeof pattern)), const void *));
    static_assert(__is_same(decltype(memmem(writable, sizeof writable, pattern, sizeof pattern)), void *));
    static_assert(__is_same(decltype(strcasestr(text, "aaab")), const char *));
    static_assert(__is_same(decltype(strcasestr(label, "bar")), char *));
#endif
    return memmem(hay, sizeof hay, pattern, sizeof pattern) == hay + 1 &&
        memmem(writable, sizeof writable, pattern, 2) == writable + 1 &&
        memmem(hay + 1, 2, pattern, sizeof pattern) == NULL &&
        memmem(hay + sizeof hay, 0, pattern, 0) == hay + sizeof hay &&
        strcasestr(text, "aAaB") == text + 2 &&
        strcasestr(text, "") == text &&
        strcasestr(label, "bar") == label + 3 &&
        strcasestr(accented, other) == NULL &&
        strcasestr(label, "bar!") == NULL;
}
#endif
