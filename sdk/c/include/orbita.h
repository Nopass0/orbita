#ifndef ORBITA_C_SDK_H
#define ORBITA_C_SDK_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Write one line of ASCII. bytes must be readable for len bytes.
 * Returns 0 after a successful ABI call; returns -1 without calling the
 * kernel for a null, oversized, or non-ASCII input. */
int orb_stdout_ascii(const char *bytes, size_t len);

/* Basic kernel filesystem status values. The read function negates errors. */
enum orb_fs_status {
    ORB_FS_OK = 0,
    ORB_FS_BUFFER_TOO_SMALL = 1,
    ORB_FS_NOT_FOUND = 2,
    ORB_FS_IO_ERROR = 3,
    ORB_FS_UNSUPPORTED = 4,
    ORB_FS_INVALID_ARGUMENT = 5
};

/* Read one whole file without allocating. path must name a UTF-8 path and be
 * readable for path_len bytes. out must be writable for capacity bytes
 * (it may be NULL when capacity is zero). The output must not overlap path.
 * Returns bytes written, zero for an empty file, or a negative orb_fs_status.
 * No partial bytes are written when capacity is too small. */
int64_t orb_fs_read_into(const char *path, size_t path_len, void *out, size_t capacity);

/* Create or replace a file. path is the UTF-8 path, path_len is its byte count;
 * data must be readable for len bytes (NULL is allowed when len is zero).
 * Returns ORB_FS_OK or a positive orb_fs_status. A zero-length write creates
 * or empties the file as usual. This does not promise a physical-disk flush. */
int orb_fs_write(const char *path, size_t path_len, const void *data, size_t len);

/* Whole-file convenience adapters with the same input/buffer contracts as
 * the raw functions above. They return a byte count or zero on success,
 * respectively, and -1 with errno set on failure. Success leaves errno
 * untouched. These are not file descriptors or POSIX read/write. */
int64_t orb_read_file(const char *path, size_t path_len, void *out, size_t capacity);
int orb_write_file(const char *path, size_t path_len, const void *data, size_t len);

/* Application entry implemented by the caller. The returned code is
 * passed to Orbita's EXIT syscall by the SDK runtime. */
int orb_app_main(void);

#ifdef __cplusplus
}
#endif

#endif
