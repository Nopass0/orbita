#include "stdio.h"
#include "errno.h"
#include "orbita.h"

enum { STREAM_LIMIT = 16, READ_LIMIT = 65536, PATH_LIMIT = 4096 };

struct orb_c_file {
    uint64_t token;
    unsigned end_of_file;
    unsigned error;
    unsigned has_pushback;
    unsigned char pushed_byte;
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

/* Read at most total bytes (nonzero) into a checked destination, consuming the local
 * pushback first. Report a new failure separately from the sticky indicator,
 * so fgets can distinguish an error on this call from an earlier error. */
static size_t read_bytes(FILE *f, unsigned char *bytes, size_t total, int *failed) {
    *failed = 0;
    size_t done = 0;
    if (f->has_pushback) {
        bytes[done++] = f->pushed_byte;
        f->has_pushback = 0;
    }
    while (done < total && !f->end_of_file) {
        const size_t left = total - done;
        const size_t chunk = left > READ_LIMIT ? READ_LIMIT : left;
        const int64_t got = orb_fd_read(f->token, bytes + done, chunk);
        if (got < 0 || (uint64_t)got > chunk) {
            f->error = 1;
            *failed = 1;
            errno = descriptor_errno(got);
            break;
        }
        if (got == 0) {
            f->end_of_file = 1;
            break;
        }
        done += (size_t)got;
    }
    return done;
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
        if (read_bytes(f, &byte, 1, &failed) == 0) {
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
