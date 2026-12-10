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
#endif
