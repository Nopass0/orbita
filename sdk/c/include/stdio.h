#ifndef ORBITA_FREESTANDING_STDIO_H
#define ORBITA_FREESTANDING_STDIO_H

#include <stddef.h>
#include <stdint.h>
#include <stdarg.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Orbita C SDK subset: regular binary I/O, ring 3, one thread. */
typedef struct orb_c_file FILE;
/* Standard streams. stdout and stderr write to the kernel console; stdin
 * reaches EOF because the application ABI has no console input. Closing a
 * standard stream with fclose makes that pointer unusable, as in C. */
extern FILE *stdin;
extern FILE *stdout;
extern FILE *stderr;
/* Opaque-to-callers binary stream position; copy or pass it, do not edit it. */
typedef struct { int64_t orbita_offset; } fpos_t;
#define EOF (-1)

/* Remove a file or empty directory, or replace the destination by rename. */
int remove(const char *path);
int rename(const char *from, const char *to);
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2

/* Bounded fixed-C-locale formatting, including f/F/e/E/g/G for double.
 * Supports d/i/u/o/x/X, c/s, %p (0x...), %n and %%, lengths hh/h/l/ll/j/z/t,
 * width/precision and *. Returns logical byte length excluding NUL; size
 * zero allows NULL output. Otherwise caller provides size writable bytes.
 * On error return -1 and publish an empty output string if size is nonzero:
 * ENOTSUP for unsupported specifiers (including wide I/O and positional arguments),
 * ERANGE for integer length overflow, EINVAL for malformed arguments.
 * As in C, argument types must match the format and storage must not overlap. */
int snprintf(char *buffer, size_t size, const char *format, ...);
int vsnprintf(char *buffer, size_t size, const char *format, va_list args);

/* Console and buffer output using the same bounded format subset.
 * printf/vprintf write to stdout, fprintf/vfprintf to a writable stream,
 * and sprintf/vsprintf write a terminated string to an unbounded buffer.
 * They return the byte count excluding NUL, or -1 with errno on a format,
 * argument or write error. puts appends a newline; putchar writes one byte.
 * perror reports the saved errno text. getchar returns EOF while the ABI has
 * no console input. fflush validates an unbuffered stream (NULL flushes all). */
int printf(const char *format, ...);
int vprintf(const char *format, va_list args);
int fprintf(FILE *stream, const char *format, ...);
int vfprintf(FILE *stream, const char *format, va_list args);
int sprintf(char *buffer, const char *format, ...);
int vsprintf(char *buffer, const char *format, va_list args);
int puts(const char *text);
int putchar(int byte);
int getchar(void);
void perror(const char *prefix);
int fflush(FILE *stream);

/* Input formatting for integers (d/i/u/o/x/X with hh/h/l/ll/j/z/t),
 * characters, strings and scansets, with width and * suppression.
 * sscanf reads a terminated string; fscanf reads a stream; scanf reads stdin.
 * White space in the format consumes any input white space. %n stores the
 * consumed count without counting as an assignment. Floats, %p and positional
 * arguments are not supported (ENOTSUP). Returns the assignments, zero on an
 * early matching failure, or EOF on input failure before any assignment. */
int scanf(const char *format, ...);
int vscanf(const char *format, va_list args);
int fscanf(FILE *stream, const char *format, ...);
int vfscanf(FILE *stream, const char *format, va_list args);
int sscanf(const char *input, const char *format, ...);
int vsscanf(const char *input, const char *format, va_list args);

/* Open a NUL-terminated UTF-8 path (up to 4096 bytes). "r"/"rb" read;
 * "w"/"wb" create or truncate a regular file if writable descriptors
 * are available; "a"/"ab" append or create without truncation. Other modes
 * fail with ENOTSUP. Returns NULL on failure. */
FILE *fopen(const char *path, const char *mode);
/* Release an open stream. Returns 0, or EOF and errno on failure.
 * The pointer must not be used after this call. */
int fclose(FILE *stream);
/* Read up to count objects of size bytes and return the number completed.
 * A final partial object may change destination bytes but is not counted.
 * The destination must be writable for size * count bytes unless it is zero.
 * A zero request changes neither indicators nor position. */
size_t fread(void *out, size_t size, size_t count, FILE *stream);
/* Write count objects of size bytes, sequentially, without buffering.
 * Return complete objects; a partial last object may be written. An
 * empty request does not change indicators. No durability guarantee. */
size_t fwrite(const void *in, size_t size, size_t count, FILE *stream);
/* Write one converted unsigned byte, returning it as int or EOF. */
int fputc(int byte, FILE *stream);
/* Write the terminated string except NUL; no newline is appended.
 * Return zero on success, EOF and errno on error. */
int fputs(const char *text, FILE *stream);
/* Return the next byte as an unsigned char converted to int, or EOF. */
int fgetc(FILE *stream);
/* Copy at most capacity - 1 bytes, including a consumed newline, then NUL.
 * Returns out on success or NULL on error/EOF before any byte. With capacity
 * one, stores only NUL and reads nothing. Later reads on this FILE may
 * drain up to 512 bytes read ahead. Invalid out/capacity sets EINVAL. */
char *fgets(char *out, int capacity, FILE *stream);
/* Push one unsigned byte for the next read on this stream and clear EOF.
 * Returns the converted byte, or EOF if byte is EOF, the slot is occupied,
 * or the stream is invalid. Neither writes the file nor clears its error flag. */
int ungetc(int byte, FILE *stream);
/* Return the logical byte offset after read-ahead and pushback, or the
 * absolute write cursor. An append stream opens at EOF; only its own writes
 * change its reported cursor, even if another stream extends the file.
 * On error, return -1L and set errno (ERANGE if the offset cannot fit in long).
 * Pushback at byte zero is indeterminate until read or an absolute seek. */
long ftell(FILE *stream);
/* Move a binary read stream by offset from start, logical cursor, or EOF.
 * Returns 0 and discards read-ahead/pushback and clears EOF on success.
 * Returns -1 and sets errno on failure; position and indicators are unchanged.
 * Neither success nor failure clears the stream error indicator. */
int fseek(FILE *stream, long offset, int whence);
/* Capture logical position in *position. Returns 0 or -1 and sets errno;
 * on failure the caller's output and stream indicators are unchanged. */
int fgetpos(FILE *stream, fpos_t *position);
/* Restore a position previously saved for the same binary file.
 * Clear EOF and pushback on success; do not clear the error indicator.
 * Return 0 or -1 and set errno, without changing stream state on failure. */
int fsetpos(FILE *stream, const fpos_t *position);
/* Seek to byte zero, also clearing the stream error indicator even if
 * the seek fails. Inspect errno for SDK-specific seek failures. */
void rewind(FILE *stream);
/* Query the sticky EOF/error indicators; neither tries a read. */
int feof(FILE *stream);
int ferror(FILE *stream);
/* Clear both indicators without changing position or errno. */
void clearerr(FILE *stream);

/* Remove a file or empty directory. Returns 0 or -1 with errno.
 * The current delete ABI reports filesystem failures as EIO. */
int remove(const char *path);
/* Rename to a vacant destination; the current volume does not replace an
 * existing entry. Returns 0 or -1 with errno; success preserves errno. */
int rename(const char *source, const char *destination);

#ifdef __cplusplus
}
#endif

#endif
