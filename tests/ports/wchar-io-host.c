/* Exercise wide I/O over mock byte streams; only the stream boundary is fake. */
#include <assert.h>
#include <errno.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

/* The SDK object expects data symbols; UCRT only offers stdin/stdout macros. */
#ifdef _WIN32
#undef stdin
#undef stdout
#undef stderr
static int console_slot;
FILE *stdin = (FILE *)&console_slot;
FILE *stdout = (FILE *)&console_slot;
FILE *stderr = (FILE *)&console_slot;
#endif

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

/* ASCII C-locale conversion boundary, matching sdk/c/mbascii.c. */
size_t orb_wio_mbrtowc(wchar_t *dst, const char *src, size_t count, mbstate_t *state) {
    (void)state;
    if (src == NULL) return 0;
    if (count == 0) return (size_t)-2;
    const unsigned char byte = (unsigned char)*src;
    if (byte == 0) { if (dst) *dst = 0; return 0; }
    if (byte > 0x7f) { error_slot = EILSEQ; return (size_t)-1; }
    if (dst) *dst = (wchar_t)byte;
    return 1;
}

size_t orb_wio_wcrtomb(char *dst, wchar_t value, mbstate_t *state) {
    (void)state;
    if (dst == NULL) return 1;
    if ((unsigned)value > 0x7f) { error_slot = EILSEQ; return (size_t)-1; }
    *dst = (char)value;
    return 1;
}

static const char *input;
static size_t input_at;
static int pushed;
static char output[64];
static size_t output_len;

int orb_wio_fgetc(FILE *stream) {
    (void)stream;
    if (pushed) { pushed = 0; return (unsigned char)input[input_at++]; }
    if (input[input_at] == 0) return EOF;
    return (unsigned char)input[input_at++];
}

int orb_wio_ungetc(int byte, FILE *stream) {
    (void)stream;
    if (byte == EOF || pushed) return EOF;
    pushed = 1;
    --input_at;
    return byte;
}

size_t orb_wio_fwrite(const void *data, size_t size, size_t count, FILE *stream) {
    (void)stream;
    const size_t total = size * count;
    assert(output_len + total <= sizeof output);
    memcpy(output + output_len, data, total);
    output_len += total;
    return count;
}

wint_t orb_test_fgetwc(FILE *);
wint_t orb_test_fputwc(wchar_t, FILE *);
wint_t orb_test_ungetwc(wint_t, FILE *);
wchar_t *orb_test_fgetws(wchar_t *, int, FILE *);
int orb_test_fputws(const wchar_t *, FILE *);
wint_t orb_test_getwc(FILE *);
wint_t orb_test_putwc(wchar_t, FILE *);
wint_t orb_test_getwchar(void);
wint_t orb_test_putwchar(wchar_t);
int orb_test_fwide(FILE *, int);

static void reset_input(const char *text) {
    input = text;
    input_at = 0;
    pushed = 0;
    output_len = 0;
}

int main(void) {
    reset_input("abc\n");
    assert(orb_test_fgetwc(stdin) == L'a');
    assert(orb_test_fgetwc(stdin) == L'b');
    assert(orb_test_ungetwc(L'b', stdin) == L'b');
    assert(orb_test_fgetwc(stdin) == L'b');
    assert(orb_test_ungetwc(WEOF, stdin) == WEOF);
    wchar_t line[8];
    assert(orb_test_fgetws(line, 3, stdin) == line && !wcscmp(line, L"c\n"));
    assert(orb_test_fgetws(line, 8, stdin) == NULL);
    assert(orb_test_getwchar() == WEOF);

    reset_input("");
    assert(orb_test_fputwc(L'x', stdout) == L'x');
    assert(orb_test_fputws(L"yz", stdout) == 0);
    assert(orb_test_putwc(L'!', stdout) == L'!');
    assert(output_len == 4 && !memcmp(output, "xyz!", 4));
    assert(orb_test_fwide(stdout, 1) == -1);
    assert(orb_test_fputwc((wchar_t)0x100, stdout) == WEOF && error_slot == EILSEQ);

    reset_input("?");
    assert(orb_test_fgetwc(stdin) == L'?');
    reset_input("\x80");
    error_slot = 0;
    assert(orb_test_fgetwc(stdin) == WEOF && error_slot == EILSEQ);

    reset_input("");
    assert(orb_test_getwc(stdin) == WEOF);
    printf("C wide I/O: byte streams, pushback, termination and errors checked\n");
    return 0;
}
