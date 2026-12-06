#include "stdio.h"
#include "errno.h"
#include "orbita.h"
#include <limits.h>

enum { STREAM_LIMIT = 16, READ_LIMIT = 65536, PATH_LIMIT = 4096, LINE_READ_AHEAD = 512 };

struct orb_c_file {
    uint64_t token;
    unsigned end_of_file;
    unsigned error;
    unsigned has_pushback;
    unsigned char pushed_byte;
    size_t ahead_next, ahead_end;
    unsigned char ahead[LINE_READ_AHEAD];
};

/* Private per loaded application. Tokens, not these pointers, cross the ABI. */
static FILE streams[STREAM_LIMIT];

static FILE *active_stream(FILE *stream) {
    for (size_t i = 0; i < STREAM_LIMIT; ++i) {
        if (stream == &streams[i] && streams[i].token != 0) return &streams[i];
    }
    errno = EBADF;
    return NULL;
}

static int descriptor_errno(int64_t result) {
    switch (result) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        default: return EIO;
    }
}

FILE *fopen(const char *path, const char *mode) {
    if (path == NULL || mode == NULL) {
        errno = EINVAL;
        return NULL;
    }
    if (mode[0] != 'r' ||
        (mode[1] != '\0' && (mode[1] != 'b' || mode[2] != '\0'))) {
        errno = ENOTSUP;
        return NULL;
    }
    size_t len = 0;
    while (len < PATH_LIMIT && path[len] != '\0') ++len;
    if (len == 0 || path[len] != '\0') {
        errno = EINVAL;
        return NULL;
    }
    for (size_t i = 0; i < STREAM_LIMIT; ++i) {
        if (streams[i].token != 0) continue;
        const int64_t token = orb_fd_open_read(path, len);
        if (token <= 0) {
            errno = descriptor_errno(token);
            return NULL;
        }
        streams[i] = (FILE){.token = (uint64_t)token};
        return &streams[i];
    }
    errno = EMFILE;
    return NULL;
}

int fclose(FILE *stream) {
    FILE *f = active_stream(stream);
    if (f == NULL) return EOF;
    const uint64_t token = f->token;
    *f = (FILE){0};
    const int status = orb_fd_close(token);
    if (status == 0) return 0;
    errno = descriptor_errno(status);
    return EOF;
}

/* Read one nonempty descriptor chunk into writable memory. Zero result
 * means EOF or a new error; failed distinguishes the latter. */
static size_t read_chunk(FILE *f, unsigned char *bytes, size_t chunk, int *failed) {
    const int64_t got = orb_fd_read(f->token, bytes, chunk);
    if (got < 0 || (uint64_t)got > chunk) {
        f->error = 1;
        *failed = 1;
        errno = descriptor_errno(got);
        return 0;
    }
    if (got == 0) f->end_of_file = 1;
    return (size_t)got;
}

/* Preserve the logical order: one pushed byte, unread prefetched bytes,
 * then descriptor data. Binary reads refill only their own output. */
static size_t read_bytes(FILE *f, unsigned char *bytes, size_t total, int *failed) {
    *failed = 0;
    size_t done = 0;
    if (f->has_pushback) {
        bytes[done++] = f->pushed_byte;
        f->has_pushback = 0;
    }
    while (done < total && f->ahead_next < f->ahead_end) {
        bytes[done++] = f->ahead[f->ahead_next++];
    }
    while (done < total && !f->end_of_file) {
        const size_t left = total - done;
        const size_t chunk = left > READ_LIMIT ? READ_LIMIT : left;
        const size_t got = read_chunk(f, bytes + done, chunk, failed);
        if (got == 0) break;
        done += got;
    }
    return done;
}

/* Refill a private bounded buffer only when a line reader needs a byte
 * and neither pushback nor the buffer can supply one. A short positive
 * read is not EOF; only a zero read establishes it. */
static size_t read_line_byte(FILE *f, unsigned char *byte, int *failed) {
    *failed = 0;
    if (!f->has_pushback && f->ahead_next == f->ahead_end && !f->end_of_file) {
        f->ahead_next = 0;
        f->ahead_end = read_chunk(f, f->ahead, sizeof f->ahead, failed);
        if (f->ahead_end == 0) return 0;
    }
    return read_bytes(f, byte, 1, failed);
}

size_t fread(void *out, size_t size, size_t count, FILE *stream) {
    if (size == 0 || count == 0) return 0;
    FILE *f = active_stream(stream);
    if (f == NULL) return 0;
    if (out == NULL || count > SIZE_MAX / size) {
        f->error = 1;
        errno = out == NULL ? EINVAL : ERANGE;
        return 0;
    }
    int failed;
    return read_bytes(f, out, count * size, &failed) / size;
}

int fgetc(FILE *stream) {
    unsigned char byte;
    return fread(&byte, 1, 1, stream) == 1 ? (int)byte : EOF;
}

char *fgets(char *out, int capacity, FILE *stream) {
    FILE *f = active_stream(stream);
    if (f == NULL) return NULL;
    if (out == NULL || capacity <= 0) {
        errno = EINVAL;
        return NULL;
    }
    /* A capacity of one permits only the terminator and performs no read. */
    size_t used = 0;
    const size_t limit = (size_t)capacity - 1;
    while (used < limit) {
        unsigned char byte;
        int failed;
        if (read_line_byte(f, &byte, &failed) == 0) {
            if (failed || used == 0) return NULL;
            break;
        }
        ((unsigned char *)out)[used++] = byte;
        if (byte == '\n') break;
    }
    out[used] = '\0';
    return out;
}

int ungetc(int byte, FILE *stream) {
    if (byte == EOF) return EOF;
    FILE *f = active_stream(stream);
    if (f == NULL || f->has_pushback) return EOF;
    f->pushed_byte = (unsigned char)byte;
    f->has_pushback = 1;
    f->end_of_file = 0;
    return (int)f->pushed_byte;
}

/* The guest descriptor is ahead of the stream by the unread bytes and the
 * single pushed byte. On binary streams, pushback at byte zero leaves the
 * position unspecified by C; Orbita reports it as an invalid position. */
static int64_t logical_position(const FILE *f) {
    const int64_t cursor = orb_fd_seek(f->token, 0, SEEK_CUR);
    if (cursor < 0) {
        errno = descriptor_errno(cursor);
        return -1;
    }
    const int64_t pending = (int64_t)(f->ahead_end - f->ahead_next) + (int64_t)f->has_pushback;
    if (cursor < pending) {
        errno = EINVAL;
        return -1;
    }
    return cursor - pending;
}

long ftell(FILE *stream) {
    FILE *f = active_stream(stream);
    if (f == NULL) return -1L;
    const int64_t position = logical_position(f);
    if (position < 0) return -1L;
    if (position > LONG_MAX) {
        errno = ERANGE;
        return -1L;
    }
    return (long)position;
}

/* Apply an already validated seek and reset cached input only on success. */
static int reposition(FILE *f, int64_t delta, unsigned origin) {
    const int64_t result = orb_fd_seek(f->token, delta, origin);
    if (result < 0) {
        errno = descriptor_errno(result);
        return -1;
    }
    f->ahead_next = 0;
    f->ahead_end = 0;
    f->has_pushback = 0;
    f->end_of_file = 0;
    return 0;
}

int fseek(FILE *stream, long offset, int whence) {
    FILE *f = active_stream(stream);
    if (f == NULL) return -1;
    int64_t delta = (int64_t)offset;
    if (whence == SEEK_CUR) {
        const int64_t position = logical_position(f);
        if (position < 0) return -1;
        if (delta > INT64_MAX - position || delta < -position) {
            errno = EINVAL;
            return -1;
        }
        delta += position;
        whence = SEEK_SET;
    } else if (whence != SEEK_SET && whence != SEEK_END) {
        errno = EINVAL;
        return -1;
    }
    return reposition(f, delta, (unsigned)whence);
}

int fgetpos(FILE *stream, fpos_t *position) {
    FILE *f = active_stream(stream);
    if (f == NULL) return -1;
    if (position == NULL) {
        errno = EINVAL;
        return -1;
    }
    const int64_t current = logical_position(f);
    if (current < 0) return -1;
    position->orbita_offset = current;
    return 0;
}

int fsetpos(FILE *stream, const fpos_t *position) {
    FILE *f = active_stream(stream);
    if (f == NULL) return -1;
    if (position == NULL || position->orbita_offset < 0) {
        errno = EINVAL;
        return -1;
    }
    return reposition(f, position->orbita_offset, SEEK_SET);
}

void rewind(FILE *stream) {
    FILE *f = active_stream(stream);
    if (f != NULL) {
        (void)reposition(f, 0, SEEK_SET);
        f->error = 0;
    }
}

int feof(FILE *stream) {
    FILE *f = active_stream(stream);
    return f != NULL && f->end_of_file != 0;
}

int ferror(FILE *stream) {
    FILE *f = active_stream(stream);
    return f == NULL || f->error != 0;
}

void clearerr(FILE *stream) {
    FILE *f = active_stream(stream);
    if (f != NULL) {
        f->end_of_file = 0;
        f->error = 0;
    }
}
