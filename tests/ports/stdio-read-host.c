/* Mock only the descriptor boundary; stdio implementation and indicators are real. */
#include "orbita.h"
#include "stdio.h"
#include "errno.h"
#include <limits.h>
#include <math.h>
#include <assert.h>
#include <string.h>

/* Host shims for the long double helpers used by stdio_format.c. The
 * Windows host C library does not export the long double names. */
long double orb_test_fabsl(long double value) {
    return value < 0.0L ? -value : value;
}
long double orb_test_frexpl(long double value, int *exponent) {
    return (long double)frexp((double)value, exponent);
}
long double orb_test_ldexpl(long double value, int exponent) {
    return (long double)ldexp((double)value, exponent);
}

enum { INPUT_SIZE = 70001 };

static unsigned char output[INPUT_SIZE + 1];
static int error_slot;
static size_t offset;
static unsigned read_calls;
static unsigned close_calls;
static int short_reads;
static size_t line_chunk_limit;
static int long_line;
static int next_fault;
static int next_seek_fault;
static int fd_open;

static unsigned char written[INPUT_SIZE + 5];
static size_t write_offset;
static unsigned write_calls;
static unsigned write_fail_at;
static int write_short;
static int write_open;
static int write_supported;
static int append_supported;
static int append_open[2];
static size_t append_pos[2];
static unsigned append_queries;

int64_t orb_fd_append_create(const char *name, size_t len) {
    if (!append_supported) return -ORB_FS_UNSUPPORTED;
    if (len != 4 || name[0] != '/') return -ORB_FS_NOT_FOUND;
    for (size_t i = 0; i < 2; ++i) {
        if (append_open[i]) continue;
        append_open[i] = 1;
        append_pos[i] = write_offset;
        return 23 + (int64_t)i;
    }
    return -ORB_FS_DESCRIPTOR_LIMIT;
}

int64_t orb_fd_write_position(uint64_t token) {
    ++append_queries;
    if (token >= 23 && token <= 24 && append_open[token - 23])
        return (int64_t)append_pos[token - 23];
    return -ORB_FS_BAD_DESCRIPTOR;
}

int64_t orb_fd_create(const char *name, size_t len) {
    if (!write_supported) return -ORB_FS_UNSUPPORTED;
    if (write_open || len != 4 || name[0] != '/') return -ORB_FS_NOT_FOUND;
    write_open = 1;
    write_offset = 0;
    return 22;
}

int64_t orb_fd_write(uint64_t token, const void *data, size_t len) {
    const int append = token >= 23 && token <= 24 && append_open[token - 23];
    if ((!append && (token != 22 || !write_open)) ||
        len > 65536 || len > sizeof written - write_offset) return -ORB_FS_INVALID_ARGUMENT;
    if (++write_calls == write_fail_at) return -ORB_FS_IO_ERROR;
    if (write_short && len > 20000) len = 20000;
    for (size_t i = 0; i < len; ++i) written[write_offset + i] = ((const unsigned char *)data)[i];
    write_offset += len;
    if (append) append_pos[token - 23] = write_offset;
    return (int64_t)len;
}

int *orb_errno_location(void) { return &error_slot; }

/* The stream fixtures use absolute names; only pass-through is required. */
int orb_path_absolute(const char *path, char *out, size_t capacity) {
    size_t length = strlen(path);
    if (length + 1 > capacity) { error_slot = ENAMETOOLONG; return -1; }
    memcpy(out, path, length + 1);
    return 0;
}

static size_t stderr_bytes;
int64_t orb_stderr_write(const void *bytes, size_t len) {
    assert(bytes && len == 1 && *(const char *)bytes == '!');
    stderr_bytes += len;
    return (int64_t)len;
}
int64_t orb_console_write(const void *bytes, size_t len) {
    (void)bytes;
    (void)len;
    return -1;
}

/* Stdin transport fixture: one poll with no data, then short chunks. */
static const unsigned char stdin_data[] = {'x', '\n', 0, 0x80, 0xff};
static size_t stdin_next;
static unsigned stdin_calls;
static int stdin_wait;
static int stdin_fault;
int64_t orb_stdin_read(void *bytes, size_t room) {
    ++stdin_calls;
    if (stdin_fault) {
        stdin_fault = 0;
        return -ORB_FS_IO_ERROR;
    }
    if (stdin_wait) {
        stdin_wait = 0;
        return 0;
    }
    size_t left = sizeof stdin_data - stdin_next;
    if (left == 0) return ORB_STDIN_CLOSED;
    if (room > 2) room = 2;
    if (room > left) room = left;
    memcpy(bytes, stdin_data + stdin_next, room);
    stdin_next += room;
    return (int64_t)room;
}

int64_t orb_fd_open_read(const char *name, size_t len) {
    if (fd_open || len != 4 || name[0] != '/') return -ORB_FS_NOT_FOUND;
    fd_open = 1;
    offset = 0;
    return 21;
}

int64_t orb_fd_read(uint64_t token, void *out, size_t room) {
    if (token != 21 || !fd_open || room > 65536) return -ORB_FS_INVALID_ARGUMENT;
    ++read_calls;
    if (next_fault) {
        next_fault = 0;
        return -ORB_FS_IO_ERROR;
    }
    size_t remain = offset < INPUT_SIZE ? INPUT_SIZE - offset : 0;
    if (short_reads && room > 20000) room = 20000;
    if (long_line && line_chunk_limit && room > line_chunk_limit) room = line_chunk_limit;
    if (room > remain) room = remain;
    for (size_t i = 0; i < room; ++i) {
        ((unsigned char *)out)[i] = long_line ? ((offset + i) % 4096 == 4095 ? '\n' : 'A')
                                                : (unsigned char)((offset + i) & 255);
    }
    offset += room;
    return (int64_t)room;
}

int64_t orb_fd_seek(uint64_t token, int64_t delta, unsigned origin) {
    if (token != 21 || !fd_open) return -ORB_FS_BAD_DESCRIPTOR;
    if (next_seek_fault) {
        next_seek_fault = 0;
        return -ORB_FS_IO_ERROR;
    }
    if (origin > SEEK_END) return -ORB_FS_INVALID_ARGUMENT;
    int64_t base = origin == SEEK_SET ? 0 : origin == SEEK_CUR ? (int64_t)offset : INPUT_SIZE;
    if (delta > INT64_MAX - base || delta < -base) return -ORB_FS_INVALID_ARGUMENT;
    offset = (size_t)(base + delta);
    return (int64_t)offset;
}

int orb_fd_close(uint64_t token) {
    if (token >= 23 && token <= 24 && append_open[token - 23]) {
        append_open[token - 23] = 0;
        return 0;
    }
    if (token == 22 && write_open) {
        write_open = 0;
        return 0;
    }
    if (token != 21 || !fd_open) return -ORB_FS_BAD_DESCRIPTOR;
    ++close_calls;
    fd_open = 0;
    return 0;
}

/* Production stream code, deterministic short writes and failed chunks. */
static int write_checks(void) {
    if (fopen("/abc", "w") != NULL || errno != ENOTSUP) return 41;
    write_supported = 1;
    FILE *f = fopen("/abc", "wb");
    if (!f || ftell(f) != 0 || ferror(f) || feof(f)) return 42;
    for (size_t i = 0; i < INPUT_SIZE; ++i) output[i] = (unsigned char)(i % 251);
    write_fail_at = 2;
    if (fwrite(output, 3, 23333, f) != 21845 || write_calls != 2 || write_offset != 65536 ||
        errno != EIO || !ferror(f) || feof(f) || ftell(f) != 65536) return 43;
    for (size_t i = 0; i < write_offset; ++i) if (written[i] != output[i]) return 44;
    clearerr(f);
    if (fseek(f, 0, SEEK_SET) != -1 || errno != ENOTSUP || ftell(f) != 65536 || ferror(f)) return 45;
    if (fgetc(f) != EOF || errno != EBADF || !ferror(f) || ftell(f) != 65536) return 46;
    clearerr(f);
    if (fclose(f) || write_open) return 47;

    f = fopen("/abc", "w");
    write_calls = write_fail_at = 0;
    write_short = 1;
    errno = EDOM;
    if (!f || ftell(f) != 0 || errno != EDOM ||
        fwrite(NULL, 0, SIZE_MAX, f) != 0 || write_calls || errno != EDOM ||
        fwrite(output, 1, INPUT_SIZE, f) != INPUT_SIZE || write_calls != 4 ||
        ftell(f) != INPUT_SIZE || ferror(f) || errno != EDOM) return 48;
    if (fputc(258, f) != 2 || fputs("XYZ", f) != 0 || fputs("", f) != 0 ||
        written[INPUT_SIZE] != 2 || written[INPUT_SIZE + 1] != 'X' ||
        written[INPUT_SIZE + 3] != 'Z' || ftell(f) != INPUT_SIZE + 4) return 49;
    fpos_t saved = {-1};
    if (fgetpos(f, &saved) != 0 || saved.orbita_offset != INPUT_SIZE + 4 ||
        fwrite(output, SIZE_MAX, 2, f) != 0 || errno != ERANGE ||
        !ferror(f) || ftell(f) != INPUT_SIZE + 4 || fclose(f)) return 50;

    FILE *reader = fopen("/abc", "r");
    if (!reader || fputc('z', reader) != EOF || errno != EBADF || !ferror(reader) ||
        ftell(reader) != 0 || fclose(reader)) return 51;
    return 0;
}

/* The kernel owns append cursors; FILE may not derive them from byte counts. */
static int append_checks(void) {
    const size_t initial = 3;
    write_offset = initial;
    written[2] = 0xfe;
    if (fopen("/abc", "ab") != NULL || errno != ENOTSUP || write_offset != initial ||
        fopen("/abc", "a+") != NULL || errno != ENOTSUP) return 52;
    append_supported = 1;
    FILE *a = fopen("/abc", "a");
    FILE *b = fopen("/abc", "ab");
    if (!a || !b || ftell(a) != (long)initial || ftell(b) != (long)initial ||
        fopen("/abc", "ab") != NULL || errno != EMFILE) return 53;
    const unsigned before = append_queries;
    if (fputc(0xaa, a) != 0xaa || append_queries != before ||
        ftell(b) != (long)initial || ftell(a) != (long)initial + 1) return 54;
    if (fputc(0x00, b) != 0 || ftell(b) != (long)initial + 2 ||
        ftell(a) != (long)initial + 1) return 55;
    write_fail_at = write_calls + 1;
    if (fputc('!', a) != EOF || errno != EIO || !ferror(a) ||
        ftell(a) != (long)initial + 1 || write_offset != initial + 2) return 56;
    clearerr(a);
    fpos_t saved = {-1};
    if (fputc('Z', a) != 'Z' || fgetpos(a, &saved) != 0 ||
        saved.orbita_offset != (int64_t)initial + 3 || ferror(a) ||
        written[2] != 0xfe || written[3] != 0xaa || written[4] != 0x00 ||
        written[5] != 'Z' || fclose(a) || fclose(b)) return 57;
    return 0;
}

int main(void) {
    stdin_wait = 1;
    unsigned char binary[8] = {0};
    char stdin_line[4];
    assert(fread(binary, 0, 2, stdin) == 0 && stdin_calls == 0);
    assert(fgets(stdin_line, sizeof stdin_line, stdin) == stdin_line);
    assert(strcmp(stdin_line, "x\n") == 0 && stdin_calls == 2 && !feof(stdin));
    assert(ungetc('!', stdin) == '!');
    assert(fread(binary, 1, sizeof binary, stdin) == 4);
    assert(memcmp(binary, (unsigned char[]){'!',0,0x80,0xff}, 4) == 0);
    assert(feof(stdin) && !ferror(stdin));
    clearerr(stdin);
    stdin_fault = 1;
    errno = 0;
    assert(fread(binary, 1, 1, stdin) == 0 && !feof(stdin) && ferror(stdin) && errno == EIO);
    clearerr(stdin);
    assert(fread(binary, 1, 1, stdin) == 0 && feof(stdin) && !ferror(stdin));

    assert(fputc('!', stderr) == '!' && stderr_bytes == 1);
    errno = EDOM;
    FILE *f = fopen("/abc", "rb");
    if (!f || errno != EDOM || feof(f) || ferror(f)) return 1;
    if (fread(NULL, 0, SIZE_MAX, f) || read_calls != 0 || ferror(f)) return 2;
    next_fault = 1;
    if (fgetc(f) != EOF || errno != EIO || !ferror(f) || feof(f) || offset != 0) return 3;
    clearerr(f);
    if (ferror(f) || feof(f) || errno != EIO) return 4;
    output[INPUT_SIZE] = 42;
    short_reads = 1;
    if (fread(output, 1, INPUT_SIZE, f) != INPUT_SIZE ||
        feof(f) || ferror(f) || output[INPUT_SIZE] != 42 || read_calls != 5) return 5;
    for (size_t i = 0; i < INPUT_SIZE; ++i) if (output[i] != (unsigned char)(i & 255)) return 6;
    if (fgetc(f) != EOF || !feof(f) || ferror(f) || read_calls != 6) return 7;
    if (fgetc(f) != EOF || read_calls != 6) return 8;
    if (fclose(f) || close_calls != 1 || fd_open) return 9;
    f = fopen("/abc", "r");
    if (!f) return 10;
    unsigned char line[4] = {82, 82, 82, 82};
    char *out = (char *)line;
    if (fgets(out, 1, f) != out || line[0] != 0 || line[1] != 82 ||
        offset != 0 || read_calls != 6) return 11;
    if (ungetc('Q', f) != 'Q' || ungetc('X', f) != EOF ||
        fread(line, 2, 1, f) != 1 || line[0] != 'Q' || line[1] != 0 ||
        offset != 1 || read_calls != 7) return 12;
    next_fault = 1;
    if (ungetc('\n', f) != '\n' || fgets(out, sizeof line, f) != out ||
        line[0] != '\n' || line[1] != 0 || read_calls != 7 || !next_fault) return 13;
    line[0] = 82;
    if (fgets(out, sizeof line, f) != NULL || line[0] != 82 ||
        !ferror(f) || feof(f) || errno != EIO || offset != 1) return 14;
    if (fgets(out, 2, f) != out || line[0] != 1 || line[1] != 0 ||
        !ferror(f) || feof(f) || errno != EIO) return 15;
    if (ungetc('R', f) != 'R' || !ferror(f)) return 16;
    clearerr(f);
    if (ferror(f) || feof(f) || fgetc(f) != 'R' || fgetc(f) != 2 ||
        offset != 513 || read_calls != 9 ||
        fgets(out, 0, f) != NULL || offset != 513 || errno != EINVAL) return 17;
    if (ungetc('S', f) != 'S' || fclose(f) || close_calls != 2 || fd_open) return 18;
    f = fopen("/abc", "rb");
    if (!f || fgetc(f) != 0 || fclose(f) || fd_open) return 19;
    for (size_t short_chunk = 0; short_chunk <= 255; short_chunk += 255) {
        const unsigned expected_refills = short_chunk ? 17 : 8;
        long_line = 1;
        line_chunk_limit = short_chunk;
        f = fopen("/abc", "rb");
        if (!f) return 20;
        const unsigned start = read_calls;
        output[4097] = 42;
        if (fgets((char *)output, 4097, f) != (char *)output ||
            output[4095] != '\n' || output[4096] != 0 || output[4097] != 42 ||
            feof(f) || ferror(f) || read_calls - start != expected_refills) return 21;
        for (size_t i = 0; i < 4095; ++i) if (output[i] != 'A') return 22;
        if (ungetc('Z', f) != 'Z' || fread(line, 1, 2, f) != 2 ||
            line[0] != 'Z' || line[1] != 'A' ||
            read_calls - start != expected_refills + (short_chunk ? 0 : 1) || fclose(f)) return 23;
    }
    long_line = 0;
    f = fopen("/abc", "rb");
    if (!f || ftell(f) != 0L || ungetc('Q', f) != 'Q' ||
        ftell(f) != -1L || errno != EINVAL || fseek(f, 0, SEEK_CUR) != -1 ||
        errno != EINVAL || fgetc(f) != 'Q' || ftell(f) != 0L || offset != 0) return 24;
    if (fgets(out, 4, f) != out || ftell(f) != 3L || offset != 512 ||
        ungetc('Z', f) != 'Z' || ftell(f) != 2L ||
        fseek(f, -3, SEEK_CUR) != -1 || errno != EINVAL ||
        fseek(f, 0, 3) != -1 || errno != EINVAL || fgetc(f) != 'Z' || ftell(f) != 3L) return 25;
    if (fseek(f, 2, SEEK_CUR) != 0 || ftell(f) != 5L || offset != 5 || fgetc(f) != 5) return 26;
    if (fseek(f, -1, SEEK_END) != 0 || ftell(f) != INPUT_SIZE - 1L ||
        fgetc(f) != (INPUT_SIZE - 1) % 256 || fgetc(f) != EOF || !feof(f) ||
        fseek(f, LONG_MIN, SEEK_END) != -1 || !feof(f) ||
        ftell(f) != INPUT_SIZE || fseek(f, 0, SEEK_SET) != 0 || feof(f)) return 27;
    next_fault = 1;
    if (fgetc(f) != EOF || !ferror(f) || fseek(f, 1, SEEK_SET) != 0 ||
        !ferror(f) || fgetc(f) != 1) return 28;
    if (fseek(f, LONG_MAX, SEEK_SET) != 0 || ftell(f) != LONG_MAX) return 29;
    /* LLP64 hosts have a 32-bit long but the descriptor cursor is 64-bit. */
    const fpos_t maximum = {INT64_MAX};
    fpos_t after = {0};
    if (fsetpos(f, &maximum) != 0 || fseek(f, 1, SEEK_CUR) != -1 || errno != EINVAL ||
        fgetpos(f, &after) != 0 || after.orbita_offset != INT64_MAX || !ferror(f) || fclose(f) != 0 ||
        fseek(NULL, 0, SEEK_SET) != -1 || errno != EBADF ||
        ftell(NULL) != -1L || errno != EBADF) return 29;
    f = fopen("/abc", "rb");
    if (!f) return 30;
    fpos_t saved = {12345};
    if (ungetc('Q', f) != 'Q' || fgetpos(f, &saved) != -1 || errno != EINVAL ||
        saved.orbita_offset != 12345 || fgetc(f) != 'Q' || ftell(f) != 0) return 31;
    if (fgets(out, 4, f) != out || offset != 512 || ungetc('Z', f) != 'Z') return 32;
    errno = EDOM;
    const unsigned before = read_calls;
    if (fgetpos(f, &saved) != 0 || saved.orbita_offset != 2 ||
        read_calls != before || offset != 512 || errno != EDOM) return 33;
    const fpos_t invalid = {-1};
    if (fsetpos(f, &invalid) != -1 || errno != EINVAL || fgetc(f) != 'Z') return 34;
    if (fsetpos(f, &saved) != 0 || offset != 2 || fgetc(f) != 2 ||
        fseek(f, LONG_MAX, SEEK_SET) != 0 || fgetpos(f, &saved) != 0 ||
        saved.orbita_offset != LONG_MAX || fgetc(f) != EOF || !feof(f)) return 35;
    if (fsetpos(f, &saved) != 0 || feof(f) || ftell(f) != LONG_MAX) return 36;
    next_fault = 1;
    if (fgetc(f) != EOF || !ferror(f) || fgetc(f) != EOF || !feof(f)) return 37;
    next_seek_fault = 1;
    rewind(f);
    if (errno != EIO || ferror(f) || !feof(f) || offset != (size_t)LONG_MAX) return 38;
    next_fault = 1;
    clearerr(f);
    if (fgetc(f) != EOF || !ferror(f) || fsetpos(f, &saved) || !ferror(f)) return 39;
    errno = EDOM;
    rewind(f);
    if (errno != EDOM || ferror(f) || feof(f) || ftell(f) != 0 || fgetc(f) != 0 ||
        fgetpos(f, NULL) != -1 || errno != EINVAL ||
        fsetpos(f, NULL) != -1 || errno != EINVAL || fclose(f) != 0) return 40;
    const int writes = write_checks();
    return writes != 0 ? writes : append_checks();
}
