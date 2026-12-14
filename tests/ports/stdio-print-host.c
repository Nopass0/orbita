/* Compare the SDK console adapters with exact expected bytes using a fake stream. */
#include <assert.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <math.h>

/* Windows host C library lacks the long double helper names. */
long double orb_test_fabsl(long double value) {
    return value < 0.0L ? -value : value;
}
long double orb_test_frexpl(long double value, int *exponent) {
    return (long double)frexp((double)value, exponent);
}
long double orb_test_ldexpl(long double value, int exponent) {
    return (long double)ldexp((double)value, exponent);
}

/* stdio.h only forward-declares this type; the adapters never inspect it. */
struct orb_c_file { int slot; };
static struct orb_c_file console;
FILE *stdin = &console;
FILE *stdout = &console;
FILE *stderr = &console;

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static char captured[1024];
static size_t captured_len;
static int fake_input = EOF;

int orb_test_fputc(int byte, FILE *stream);
int orb_test_fputs(const char *text, FILE *stream);
size_t orb_test_fwrite(const void *input, size_t size, size_t count, FILE *stream);
int orb_test_fgetc(FILE *stream);
int orb_test_printf(const char *format, ...);
int orb_test_fprintf(FILE *stream, const char *format, ...);
int orb_test_sprintf(char *buffer, const char *format, ...);
int orb_test_vsprintf(char *buffer, const char *format, va_list args);
int orb_test_puts(const char *text);
int orb_test_putchar(int byte);
int orb_test_getchar(void);
void orb_test_perror(const char *prefix);

static void keep(const void *input, size_t length) {
    if (captured_len + length > sizeof captured) length = sizeof captured - captured_len;
    memcpy(captured + captured_len, input, length);
    captured_len += length;
}

int orb_test_fputc(int byte, FILE *stream) {
    (void)stream;
    const char value = (char)byte;
    keep(&value, 1);
    return (unsigned char)byte;
}

size_t orb_test_fwrite(const void *input, size_t size, size_t count, FILE *stream) {
    (void)stream;
    keep(input, size * count);
    return count;
}

int orb_test_fputs(const char *text, FILE *stream) {
    (void)stream;
    keep(text, strlen(text));
    return 0;
}

int orb_test_fgetc(FILE *stream) {
    (void)stream;
    return fake_input;
}

int main(void) {
    char actual[64];
    const char long_text[] = "0123456789abcdef";
    char wide[599];
    memset(wide, 'q', sizeof wide - 1);
    wide[sizeof wide - 1] = 0;

    captured_len = 0;
    assert(orb_test_printf("%d %s %#x", 7, "x", 42u) == 8);
    assert(captured_len == 8 && !memcmp(captured, "7 x 0x2a", 8));

    captured_len = 0;
    assert(orb_test_puts("ab") == 0);
    assert(captured_len == 3 && !memcmp(captured, "ab\n", 3));

    captured_len = 0;
    assert(orb_test_putchar('Z') == 'Z');
    assert(captured_len == 1 && captured[0] == 'Z');

    captured_len = 0;
    const size_t expected_long = strlen(long_text) + 1 + strlen(wide);
    assert(orb_test_printf("%s|%s", long_text, wide) == (int)expected_long);
    assert(captured_len == expected_long);
    assert(!memcmp(captured, long_text, strlen(long_text)));
    assert(captured[strlen(long_text)] == '|');
    assert(!memcmp(captured + strlen(long_text) + 1, wide, strlen(wide)));

    fake_input = 'k';
    assert(orb_test_getchar() == 'k');
    fake_input = EOF;
    assert(orb_test_getchar() == EOF);

    assert(orb_test_sprintf(actual, "%d/%s/%#x", -3, "ok", 9u) == 9);
    assert(!strcmp(actual, "-3/ok/0x9"));

    error_slot = 2;
    captured_len = 0;
    orb_test_perror("prefix");
    assert(error_slot == 2 && captured_len > 8 && !memcmp(captured, "prefix: ", 8));
    assert(captured[captured_len - 1] == '\n');
    return 0;
}
