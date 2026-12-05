#ifndef ORBITA_FREESTANDING_STDIO_H
#define ORBITA_FREESTANDING_STDIO_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Initial Orbita C SDK subset: regular binary reads, ring 3, one thread. */
typedef struct orb_c_file FILE;
#define EOF (-1)

/* Open a NUL-terminated UTF-8 path (up to 4096 bytes) in "r" or "rb" mode.
 * Other modes fail with ENOTSUP. Returns NULL and sets errno on failure. */
FILE *fopen(const char *path, const char *mode);
/* Release an open stream. Returns 0, or EOF and errno on failure.
 * The pointer must not be used after this call. */
int fclose(FILE *stream);
/* Read up to count objects of size bytes and return the number completed.
 * A final partial object may change destination bytes but is not counted.
 * The destination must be writable for size * count bytes unless it is zero.
 * A zero request changes neither indicators nor position. */
size_t fread(void *out, size_t size, size_t count, FILE *stream);
/* Return the next byte as an unsigned char converted to int, or EOF. */
int fgetc(FILE *stream);
/* Query the sticky EOF/error indicators; neither tries a read. */
int feof(FILE *stream);
int ferror(FILE *stream);
/* Clear both indicators without changing position or errno. */
void clearerr(FILE *stream);

#ifdef __cplusplus
}
#endif

#endif
