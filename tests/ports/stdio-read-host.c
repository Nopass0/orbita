/* Mock only the descriptor boundary; stdio implementation and indicators are real. */
#include "orbita.h"
#include "stdio.h"
#include "errno.h"

enum { INPUT_SIZE = 70001 };

static unsigned char output[INPUT_SIZE + 1];
static int error_slot;
static size_t offset;
static unsigned read_calls;
static unsigned close_calls;
static int short_reads;
static int next_fault;
static int fd_open;

int *orb_errno_location(void) { return &error_slot; }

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
    size_t remain = INPUT_SIZE - offset;
    if (short_reads && room > 20000) room = 20000;
    if (room > remain) room = remain;
    for (size_t i = 0; i < room; ++i) {
        ((unsigned char *)out)[i] = (unsigned char)((offset + i) & 255);
    }
    offset += room;
    return (int64_t)room;
}

int orb_fd_close(uint64_t token) {
    if (token != 21 || !fd_open) return -ORB_FS_BAD_DESCRIPTOR;
    ++close_calls;
    fd_open = 0;
    return 0;
}

int main(void) {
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
    return 0;
}
