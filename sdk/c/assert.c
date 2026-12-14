/* C assert failure reporting for the freestanding SDK. */
#include <assert.h>
#include <stdlib.h>

#include "orbita.h"

static char *append_text(char *cursor, char *limit, const char *text) {
    while (text != NULL && *text != '\0' && cursor < limit) *cursor++ = *text++;
    return cursor;
}

static char *append_unsigned(char *cursor, char *limit, unsigned int value) {
    char digits[10];
    unsigned int count = 0;
    do {
        digits[count++] = (char)('0' + value % 10u);
        value /= 10u;
    } while (value != 0u);
    while (count != 0u && cursor < limit) *cursor++ = digits[--count];
    return cursor;
}

_Noreturn void orb_assert_fail(const char *expression, const char *file,
                               unsigned int line) {
    char message[256];
    char *limit = message + sizeof message - 1;
    char *cursor = message;
    cursor = append_text(cursor, limit, "Assertion failed: ");
    cursor = append_text(cursor, limit, expression == NULL ? "?" : expression);
    cursor = append_text(cursor, limit, " (");
    cursor = append_text(cursor, limit, file == NULL ? "?" : file);
    if (cursor < limit) *cursor++ = ':';
    cursor = append_unsigned(cursor, limit, line);
    cursor = append_text(cursor, limit, ")\n");
    orb_stderr_write(message, (size_t)(cursor - message));
    abort();
}
