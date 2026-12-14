/* stdio output adapters: bounded formatting plus console and stream writes. */
#include "stdio.h"
#include "errno.h"
#include <limits.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>

int vfprintf(FILE *stream, const char *format, va_list args) {
    char local[256];
    va_list measure;
    va_copy(measure, args);
    int length = vsnprintf(local, sizeof local, format, measure);
    va_end(measure);
    if (length < 0) return -1;
    char *heap = NULL;
    if ((size_t)length >= sizeof local) {
        heap = malloc((size_t)length + 1);
        if (heap == NULL) {
            errno = ENOMEM;
            return -1;
        }
        va_list replay;
        va_copy(replay, args);
        const int measured = length;
        length = vsnprintf(heap, (size_t)measured + 1, format, replay);
        va_end(replay);
        if (length < 0 || length > measured) {
            if (length > measured) errno = ERANGE;
            free(heap);
            return -1;
        }
    }
    const char *text = heap ? heap : local;
    const size_t wrote = fwrite(text, 1, (size_t)length, stream);
    free(heap);
    return wrote == (size_t)length ? length : -1;
}

int fprintf(FILE *stream, const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vfprintf(stream, format, args);
    va_end(args);
    return result;
}

int vprintf(const char *format, va_list args) {
    return vfprintf(stdout, format, args);
}

int printf(const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vprintf(format, args);
    va_end(args);
    return result;
}

int vsprintf(char *buffer, const char *format, va_list args) {
    if (buffer == NULL) {
        errno = EINVAL;
        return -1;
    }
    return vsnprintf(buffer, (size_t)INT_MAX + 1, format, args);
}

int sprintf(char *buffer, const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vsprintf(buffer, format, args);
    va_end(args);
    return result;
}

int puts(const char *text) {
    if (text == NULL) {
        errno = EINVAL;
        return EOF;
    }
    if (fputs(text, stdout) == EOF || fputc('\n', stdout) == EOF) return EOF;
    return 0;
}

int putchar(int byte) {
    return fputc(byte, stdout);
}

/* No console input capability exists in the application ABI yet. */
int getchar(void) {
    return fgetc(stdin);
}

void perror(const char *prefix) {
    const int saved = errno;
    char line[160];
    const char *message = strerror(saved);
    if (prefix != NULL && *prefix != '\0') {
        snprintf(line, sizeof line, "%s: %s\n", prefix, message);
    } else {
        snprintf(line, sizeof line, "%s\n", message);
    }
    fputs(line, stderr);
    errno = saved;
}
