#include "orbita.h"
#include "job.h"

#include <stdint.h>
#include <string.h>

#if !defined(__x86_64__) || !defined(__ELF__)
#error "Orbita C SDK requires an x86-64 ELF toolchain"
#endif

/* Mirror orbita_abi::SyscallReq and nr for the supported operations. */
struct orb_request {
    uint64_t nr, a1, a2, a3, a4, ret;
};

_Static_assert(sizeof(void *) == 8 && sizeof(int) == 4, "Orbita x86-64 SysV layout");
_Static_assert(sizeof(struct orb_request) == 48, "Orbita ABI size");
_Static_assert(offsetof(struct orb_request, a1) == 8, "Orbita ABI a1");
_Static_assert(offsetof(struct orb_request, a2) == 16, "Orbita ABI a2");
_Static_assert(offsetof(struct orb_request, a3) == 24, "Orbita ABI a3");
_Static_assert(offsetof(struct orb_request, a4) == 32, "Orbita ABI a4");
_Static_assert(offsetof(struct orb_request, ret) == 40, "Orbita ABI return slot");

enum {
    ORB_STDOUT_WRITE = 1, ORB_FILE_WRITE = 3, ORB_EXIT = 11,
    ORB_FILE_READ_SIGNED = 12, ORB_FILE_SIGNED_CAPS = 14,
    ORB_FD_CAPS = 15, ORB_FD_OPEN = 16, ORB_FD_READ = 17, ORB_FD_CLOSE = 18,
    ORB_FD_WRITE_CAPS = 32, ORB_FD_CREATE = 33, ORB_FD_WRITE = 34,
    ORB_FD_APPEND_CAPS = 35, ORB_FD_APPEND = 36,
    ORB_FD_APPEND_CREATE_CAPS = 37, ORB_FD_APPEND_CREATE = 38, ORB_FD_WRITE_POSITION = 39,
    ORB_MAX_LINE = 1024
};
#define ORB_FILE_SIGNED_V1 UINT64_C(0x4f52424653000001)
#define ORB_FD_V1 UINT64_C(0x4f52424644000001)
#define ORB_FD_WRITE_V1 UINT64_C(0x4f52424657000001)
#define ORB_FD_APPEND_V1 UINT64_C(0x4f52424641000001)
#define ORB_FD_APPEND_CREATE_V1 UINT64_C(0x4f52424643000001)

/* Send the operation and four arguments through a stack-owned request.
 * Returns the raw 64-bit result from the Orbita gate. */
static uint64_t orb_call(uint64_t op, uint64_t first, uint64_t second,
                         uint64_t third, uint64_t fourth) {
    struct orb_request request = {op, first, second, third, fourth, 0};
    register uint64_t result __asm__("rax") = op;
    __asm__ volatile("syscall" : "+a"(result) : "D"(&request)
                     : "rcx", "rdx", "r8", "r9", "r10", "r11", "memory", "cc");
    return result;
}

/* Zero and small values are errors, including responses from older kernels. */
uintptr_t orb_heap_request_pages(size_t bytes) {
    uintptr_t result = orb_call(181, bytes, 0, 0, 0);
    const uintptr_t base = UINT64_C(64) << 39;
    return result >= base && result < base + (UINT64_C(1) << 39)
           && !(result & 4095) ? result : 0;
}

/* A binary may supply its own allocator page budget. The default alias
 * calls the validated gate directly, with no per-allocation branch. */
uintptr_t orb_heap_grow(size_t bytes)
    __attribute__((weak, alias("orb_heap_request_pages")));

uint64_t orb_start_section(unsigned section, char *out, size_t size) {
    return orb_call(47, section, (uintptr_t)out, size, 0);
}

int orb_stdout_ascii(const char *bytes, size_t len) {
    if (bytes == NULL || len > ORB_MAX_LINE) {
        return -1;
    }
    for (size_t i = 0; i < len; ++i) {
        if ((unsigned char)bytes[i] > 127) {
            return -1;
        }
    }
    return orb_call(ORB_STDOUT_WRITE, (uintptr_t)bytes, len, 0, 0) == 0 ? 0 : -1;
}

/* Console output shared with C stdio. The kernel accepts UTF-8 text and a
 * bounded line, so long writes are split without cutting a UTF-8 sequence. */
int64_t orb_console_write(const void *bytes, size_t len) {
    const unsigned char *data = bytes;
    if (data == NULL && len != 0) return -1;
    size_t done = 0;
    while (done < len) {
        size_t chunk = len - done;
        if (chunk > ORB_MAX_LINE) {
            chunk = ORB_MAX_LINE;
            while (chunk > 1 && (data[done + chunk] & 0xc0) == 0x80) --chunk;
        }
        if (orb_call(ORB_STDOUT_WRITE, (uintptr_t)(data + done), chunk, 0, 0) != 0) return -1;
        done += chunk;
    }
    return (int64_t)done;
}

int64_t orb_fs_read_into(const char *path, size_t path_len, void *out, size_t capacity) {
    unsigned char empty_slot = 0;
    if (path == NULL || path_len == 0 || (out == NULL && capacity != 0)) {
        return -ORB_FS_INVALID_ARGUMENT;
    }
    if (orb_call(ORB_FILE_SIGNED_CAPS, 0, 0, 0, 0) != ORB_FILE_SIGNED_V1) {
        return -ORB_FS_UNSUPPORTED;
    }
    /* A zero-capacity read uses a valid pointer to distinguish it from a size query. */
    void *buffer = capacity == 0 ? &empty_slot : out;
    int64_t count = (int64_t)orb_call(ORB_FILE_READ_SIGNED, (uintptr_t)path, path_len,
                                      (uintptr_t)buffer, capacity);
    if (count >= 0 && (uint64_t)count <= capacity) {
        return count;
    }
    if (count >= -ORB_FS_INVALID_ARGUMENT && count < 0) {
        return count;
    }
    return -ORB_FS_IO_ERROR;
}

int orb_fs_write(const char *path, size_t path_len, const void *data, size_t len) {
    const unsigned char empty_slot = 0;
    if (path == NULL || path_len == 0 || (data == NULL && len != 0)) {
        return ORB_FS_INVALID_ARGUMENT;
    }
    const void *buffer = len == 0 ? &empty_slot : data;
    uint64_t status = orb_call(ORB_FILE_WRITE, (uintptr_t)path, path_len, (uintptr_t)buffer, len);
    return status <= ORB_FS_INVALID_ARGUMENT ? (int)status : ORB_FS_IO_ERROR;
}

int orb_fd_available(void) {
    return orb_call(ORB_FD_CAPS, 0, 0, 0, 0) == ORB_FD_V1;
}

int64_t orb_fd_open_read(const char *path, size_t path_len) {
    if (!orb_fd_available()) return -ORB_FS_UNSUPPORTED;
    if (path == NULL || path_len == 0 || path_len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(ORB_FD_OPEN, (uintptr_t)path, path_len, 0, 0);
    if (result > 0 || (result < 0 && result >= -ORB_FS_PERMISSION_DENIED)) return result;
    return -ORB_FS_IO_ERROR;
}

int64_t orb_fd_open_write(const char *path, size_t path_len) {
    if (path == NULL || path_len == 0 || path_len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(87, (uintptr_t)path, path_len, 0, 0);
    if (result > 0) return result;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_stdin_pending(void) {
    return (int64_t)orb_call(86, 0, 0, 0, 0);
}

int64_t orb_fd_open_rw(const char *path, size_t path_len) {
    if (path == NULL || path_len == 0 || path_len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(89, (uintptr_t)path, path_len, 0, 0);
    if (result > 0) return result;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

/* Duplicate a read/write token. The new token shares the open file
 * description, so both move the same cursor. `minimum` is a floor, matching
 * F_DUPFD's "lowest free descriptor at or above arg" request. */
int64_t orb_fd_flags(uint64_t fd, int set, int flags) {
    return (int64_t)orb_call(154, fd, set, flags & 0x80800, 0);
}

int64_t orb_fd_dup(uint64_t token, uint64_t minimum) {
    if (token == 0 || minimum > (uint64_t)INT64_MAX) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(90, token, minimum, 0, 0);
    if (result > 0) return result;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_std_link(const void *old_path, size_t old_len,
                     const void *new_path, size_t new_len) {
    if (old_path == NULL || old_len == 0 || new_path == NULL || new_len == 0)
        return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(88, (uintptr_t)old_path, old_len,
                                             (uintptr_t)new_path, new_len);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_fd_read(uint64_t token, void *out, size_t capacity) {
    if (!orb_fd_available()) return -ORB_FS_UNSUPPORTED;
    if ((out == NULL && capacity != 0) || capacity > 65536) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t count = (int64_t)orb_call(ORB_FD_READ, token, (uintptr_t)out, capacity, 0);
    if ((count >= 0 && (uint64_t)count <= capacity) ||
        (count < 0 && count >= -ORB_FS_PERMISSION_DENIED)) return count;
    return -ORB_FS_IO_ERROR;
}

int orb_fd_close(uint64_t token) {
    if (!orb_fd_available()) return -ORB_FS_UNSUPPORTED;
    const int64_t status = (int64_t)orb_call(ORB_FD_CLOSE, token, 0, 0, 0);
    return status <= 0 && status >= -ORB_FS_PERMISSION_DENIED ? (int)status : -ORB_FS_IO_ERROR;
}

#ifdef ORBITA_C_START_ATEXIT
/* Only C/C++ package entry points drain C handlers on return. */
extern void orb_c_drain_exit_handlers(void);
#endif

/* Load entry point named by ORBEXEC. In Ring 3 EXIT does not return.
 * In the trusted legacy fixture it records the code before returning. */
extern void (*__init_array_start[])(void) __attribute__((weak));
extern void (*__init_array_end[])(void) __attribute__((weak));

static void orb_run_cpp_initializers(void) {
    if (__init_array_start == NULL) return;
    for (void (**entry)(void) = __init_array_start; entry < __init_array_end; ++entry) {
        if (*entry != NULL) (*entry)();
    }
}

int orb_main(const void *unused_legacy_table) {
    (void)unused_legacy_table;
#ifdef ORBITA_C_START_ATEXIT
    orb_signal_start();
#endif
    orb_run_cpp_initializers();
    int code = orb_app_main();
#ifdef ORBITA_C_START_ATEXIT
    orb_c_drain_exit_handlers();
#endif
    (void)orb_call(ORB_EXIT, (uint32_t)code, 0, 0, 0);
    return code;
}

/* Entry points used by the native Rust standard library platform layer. */
/* Timer upcalls are delivered only when the interrupted user RIP lies in
 * the range registered by this process. Older kernels leave scheduling cooperative. */
int orb_std_set_quantum(uintptr_t begin, uintptr_t end, uintptr_t handler) {
    return (int)orb_call(45, begin, end, handler, 0);
}

uintptr_t orb_std_interrupted_pc(void) {
    return orb_call(46, 0, 0, 0, 0);
}

int64_t orb_stderr_write(const void *bytes, size_t len) {
    if (len == 0) return 0;
    if (!bytes || len > INT64_MAX) return -1;
    return orb_call(73, (uintptr_t)bytes, len, 0, 0) == 0 ? (int64_t)len : -1;
}

int64_t orb_std_write(const void *bytes, size_t len) {
    if (len == 0) return 0;
    return orb_call(ORB_STDOUT_WRITE, (uintptr_t)bytes, len, 0, 0) == 0 ? (int64_t)len : -1;
}

uint64_t orb_std_millis(void) {
    return orb_call(8, 0, 0, 0, 0);
}

/* Preserve the signed RTC error for C time(). The Rust adapter below
 * retains its original fallback to zero. */
int64_t orb_rtc_seconds(void) {
    return (int64_t)orb_call(44, 0, 0, 0, 0);
}

uint64_t orb_std_unix_time(void) {
    const int64_t seconds = orb_rtc_seconds();
    return seconds > 0 ? (uint64_t)seconds : 0;
}

/* Keep the legacy Rust adapter above unchanged; C needs a distinct error
 * result and must not read a positive unknown-call status as epoch seconds. */
int orb_c_realtime_available(void) {
    const uint64_t version = UINT64_C(0x4f52425455000001);
    return orb_call(44, version, 0, 0, 0) == version;
}

int64_t orb_c_unix_seconds(void) {
    if (!orb_c_realtime_available()) return -ORB_FS_UNSUPPORTED;
    return (int64_t)orb_call(44, 0, 0, 0, 0);
}

_Noreturn void orb_std_exit(int code) {
    (void)orb_call(ORB_EXIT, (uint32_t)code, 0, 0, 0);
    __builtin_trap();
}

int64_t orb_fd_seek(uint64_t token, int64_t offset, unsigned origin) {
    if (orb_call(29, 0, 0, 0, 0) != UINT64_C(0x4f52425345000001)) return -ORB_FS_UNSUPPORTED;
    return (int64_t)orb_call(30, token, (uint64_t)offset, origin, 0);
}

/* Preserve the entry point used by the upstream Rust standard library. */
int64_t orb_std_seek(uint64_t token, int64_t offset, unsigned origin) {
    return orb_fd_seek(token, offset, origin);
}

int64_t orb_std_exists(const void *path, size_t len) {
    int64_t result = (int64_t)orb_call(31, (uintptr_t)path, len, 0, 0);
    /* Older kernels return a positive Unsupported status for unknown ops. */
    return result <= 1 ? result : -ORB_FS_UNSUPPORTED;
}

/* Directory listing: newline-separated names, directories end in '/'.
 * A null buffer with zero capacity asks for the exact byte length. */
int64_t orb_std_list(const void *path, size_t len, void *out, size_t capacity) {
    if (path == NULL || len == 0 || (out == NULL && capacity != 0)) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(13, (uintptr_t)path, len, (uintptr_t)out, capacity);
}

/* Remove a file or an empty directory. Returns zero or a positive status. */
int orb_std_delete(const void *path, size_t len) {
    if (path == NULL || len == 0) return ORB_FS_INVALID_ARGUMENT;
    return (int)orb_call(5, (uintptr_t)path, len, 0, 0);
}

/* Path metadata into a caller-owned block; see the header contract. */
int64_t orb_std_stat(const void *path, size_t len, struct orb_stat *out) {
    if (path == NULL || len == 0 || out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(41, (uintptr_t)path, len,
                                             (uintptr_t)out, sizeof *out);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    /* An older kernel reports a positive Unsupported status for nr 41. */
    return -ORB_FS_UNSUPPORTED;
}

/* Path metadata without following a final symbolic link. */
int64_t orb_std_lstat(const void *path, size_t len, struct orb_stat *out) {
    if (path == NULL || len == 0 || out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(169, (uintptr_t)path, len,
                                             (uintptr_t)out, sizeof *out);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    /* An older kernel reports a positive Unsupported status for nr 169. */
    return -ORB_FS_UNSUPPORTED;
}

/* Replaces the permission bits of a path. */
int64_t orb_std_chmod(const void *path, size_t len, uint32_t mode) {
    if (path == NULL || len == 0 || mode > 07777) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(59, (uintptr_t)path, len, mode, 0);
}

/* Stores owner/group ids on a path. u32::MAX means "leave unchanged". */
int64_t orb_std_chown(const void *path, size_t len, uint32_t owner, uint32_t group) {
    if (path == NULL || len == 0) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(91, (uintptr_t)path, len, owner, group);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

/* Stores owner/group ids on the path itself without following a final symlink. */
int64_t orb_std_lchown(const void *path, size_t len, uint32_t owner, uint32_t group) {
    if (path == NULL || len == 0) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(168, (uintptr_t)path, len, owner, group);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_fd_chown(uint64_t token, uint32_t owner, uint32_t group) {
    if (token == 0) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(92, token, owner, group, 0);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

/* Advisory path lock: 0 unlock, 1 exclusive try, 2 shared try. */
int64_t orb_std_lock(const void *path, size_t len, uint32_t operation) {
    if (path == NULL || len == 0 || operation > 2) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(60, (uintptr_t)path, len, operation, 0);
}

/* Create a directory (with parents). Returns zero or a negative status. */
int64_t orb_std_mkdir(const void *path, size_t len) {
    if (path == NULL || len == 0) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(42, (uintptr_t)path, len, 0, 0);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

/* Rename a path to a vacant destination. */
int64_t orb_std_rename(const void *old_path, size_t old_len,
                       const void *new_path, size_t new_len) {
    if (old_path == NULL || old_len == 0 || new_path == NULL || new_len == 0)
        return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(43, (uintptr_t)old_path, old_len,
                                             (uintptr_t)new_path, new_len);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

/* Symbolic links and file-size/flush adapters used by the C POSIX layer and
 * the Rust std PAL. All paths are absolute and bounded by the caller. */
int64_t orb_std_symlink(const void *target, size_t target_len,
                        const void *link, size_t link_len) {
    if (target == NULL || target_len == 0 || link == NULL || link_len == 0)
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(78, (uintptr_t)link, link_len,
                             (uintptr_t)target, target_len);
}

int64_t orb_std_readlink(const void *path, size_t len, void *out, size_t capacity) {
    if (path == NULL || len == 0 || (out == NULL && capacity != 0))
        return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(79, (uintptr_t)path, len,
                                             (uintptr_t)out, capacity);
    if (result >= 0) return result;
    if (result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_std_truncate(const void *path, size_t len, uint64_t size) {
    if (path == NULL || len == 0) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(80, (uintptr_t)path, len, size, 0);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_std_fsync(const void *path, size_t len) {
    if (path == NULL || len == 0) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(81, (uintptr_t)path, len, 0, 0);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_fd_truncate(uint64_t token, uint64_t size) {
    return (int64_t)orb_call(82, token, size, 0, 0);
}

int64_t orb_fd_fsync(uint64_t token) {
    return (int64_t)orb_call(83, token, 0, 0, 0);
}

int64_t orb_fd_stat(uint64_t token, struct orb_stat *out) {
    if (out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t result = (int64_t)orb_call(84, token, (uintptr_t)out,
                                             sizeof *out, 0);
    if (result == 0) return 0;
    if (result < 0 && result >= -ORB_FS_PERMISSION_DENIED) return result;
    return -ORB_FS_UNSUPPORTED;
}

int64_t orb_fd_chmod(uint64_t token, uint32_t mode) {
    if (mode > 07777) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(85, token, mode, 0, 0);
}

/* TCP/UDP adapters used by the Rust std net PAL. Kernel ids are small table
 * indices; this layer maps them into the distinct POSIX-fd range so poll and
 * close can separate them from regular-file tokens. */
static int socket_decode(uint64_t token, int udp, uint64_t *id) {
    if (token < ORB_SOCKET_FD_BASE || token > 0xffffffffu) return -1;
    if (((token & ORB_SOCKET_FD_UDP) != 0) != (udp != 0)) return -1;
    *id = token & ORB_SOCKET_FD_ID_MASK;
    return 0;
}

static int64_t socket_encode(uint64_t id, int udp) {
    if (id > ORB_SOCKET_FD_ID_MASK) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)(ORB_SOCKET_FD_BASE | (udp ? ORB_SOCKET_FD_UDP : 0) | id);
}

int orb_socket_is_fd(uint64_t token) {
    return token >= ORB_SOCKET_FD_BASE && token <= 0xffffffffu;
}

int64_t orb_net_sleep(uint64_t deadline, int check_only) {
    return (int64_t)orb_call(98, deadline, check_only != 0, 0, 0);
}

int64_t orb_socket_poll(uint64_t token) {
    if (!orb_socket_is_fd(token)) return -ORB_FS_BAD_DESCRIPTOR;
    const int udp = (token & ORB_SOCKET_FD_UDP) != 0;
    uint64_t id;
    if (socket_decode(token, udp, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(udp ? 94 : 93, id, 0, 0, 0);
}

int orb_socket_close_fd(uint64_t token) {
    const int udp = (token & ORB_SOCKET_FD_UDP) != 0;
    uint64_t id;
    if (socket_decode(token, udp, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    const int64_t result = (int64_t)orb_call(udp ? 56 : 23, id, 0, 0, 0);
    /* TCP close reports 1 on success, UDP close reports 0. */
    if (result < 0) return (int)result;
    return (udp ? result == 0 : result > 0) ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}

int64_t orb_socket_connect(uint32_t address, uint16_t port) {
    return orb_socket_connect_ttl(address, port, 0);
}

int64_t orb_socket_ttl(uint64_t token, uint32_t ttl) {
    uint64_t id;
    int udp = (token & ORB_SOCKET_FD_UDP) != 0;
    if (socket_decode(token, udp, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(udp ? (ttl ? 63 : 64) : (ttl ? 61 : 62), id, ttl, 0, 0);
}

int64_t orb_socket_connect_ttl(uint32_t address, uint16_t port, uint32_t ttl) {
    const int64_t id = (int64_t)orb_call(20, address, port, ttl, 0);
    return id >= 0 ? socket_encode((uint64_t)id, 0) : id;
}

int64_t orb_socket_send(uint64_t token, const void *data, size_t length) {
    uint64_t id;
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(21, id, (uintptr_t)data, length, 0);
}

int64_t orb_socket_recv(uint64_t token, void *data, size_t length) {
    uint64_t id;
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(22, id, (uintptr_t)data, length, 0);
}

int64_t orb_socket_shutdown(uint64_t token, uint32_t directions) {
    uint64_t id;
    if (directions < 1 || directions > 3) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(74, id, directions, 0, 0);
}

int64_t orb_socket_keepalive(uint64_t token, uint32_t idle, uint32_t interval, uint32_t count) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(97, id, idle, interval, count);
}

int64_t orb_socket_control(uint64_t token, uint32_t operation, uint32_t value) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(99, id, operation, value, 0);
}

int64_t orb_socket_sndbuf(uint64_t token, uint32_t length) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(96, id, length, 0, 0);
}

int64_t orb_socket_send_urgent(uint64_t token, const void *data, size_t length) {
    uint64_t id;
    if (!data || !length || length > 512) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(21, id, (uintptr_t)data, length, 1);
}

int64_t orb_socket_set_inline(uint64_t token, uint32_t enabled) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(95, id, enabled, 0, 0);
}

int64_t orb_socket_read(uint64_t token, void *data, size_t length, uint32_t peek) {
    uint64_t id;
    if ((!data && length) || peek > 5) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(75, id, (uintptr_t)data, length, peek);
}

int64_t orb_socket_local(uint64_t token, void *address, size_t capacity) {
    uint64_t id;
    if (!address || capacity < 6) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(76, id, (uintptr_t)address, capacity, 0);
}

int64_t orb_socket_close(uint64_t token) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(23, id, 0, 0, 0);
}

int64_t orb_socket_state(uint64_t token) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(24, id, 0, 0, 0);
}

int64_t orb_socket_listen(uint32_t address, uint16_t port) {
    const int64_t id = (int64_t)orb_call(50, address, port, 0, 0);
    return id >= 0 ? socket_encode((uint64_t)id, 0) : id;
}

int64_t orb_socket_accept(uint64_t listener) {
    uint64_t id;
    if (socket_decode(listener, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    const int64_t child = (int64_t)orb_call(51, id, 0, 0, 0);
    return child > 0 ? socket_encode((uint64_t)child, 0) : child;
}

/* Writes six bytes: IPv4 address then big-endian port. */
int64_t orb_socket_peer(uint64_t token, void *address, size_t capacity) {
    uint64_t id;
    if (address == NULL || capacity < 6) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(52, id, (uintptr_t)address, capacity, 0);
}

int64_t orb_socket_udp_bind(uint32_t address, uint16_t port) {
    const int64_t id = (int64_t)orb_call(53, address, port, 0, 0);
    return id >= 0 ? socket_encode((uint64_t)id, 1) : id;
}

int64_t orb_socket_udp_connect(uint64_t token, uint32_t address, uint16_t port) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(77, id, address, port, 0);
}

int64_t orb_socket_udp_send(uint64_t token, const void *data, size_t length,
                            const void *destination) {
    uint64_t id;
    if ((data == NULL && length != 0) || length > 1472)
        return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(54, id, (uintptr_t)data, length, (uintptr_t)destination);
}

int64_t orb_socket_udp_recv(uint64_t token, void *data, size_t length, void *source) {
    uint64_t id;
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(55, id, (uintptr_t)data, length, (uintptr_t)source);
}

int64_t orb_socket_udp_peek(uint64_t token, void *data, size_t length, void *source) {
    uint64_t id;
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(70, id, (uintptr_t)data, length, (uintptr_t)source);
}

int64_t orb_socket_udp_close(uint64_t token) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(56, id, 0, 0, 0);
}

/* Resolve an IPv4 name; returns the address or a negative status. */
int64_t orb_socket_resolve(const char *name, size_t length) {
    return orb_socket_resolve_at(name, length, 0, 0);
}

/* Same with an explicit DNS server (zero address/port keeps the gateway:53
 * default). address is IPv4 in host order. */
int64_t orb_socket_resolve_at(const char *name, size_t length,
                              uint32_t address, uint16_t port) {
    if (name == NULL || length == 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(57, (uintptr_t)name, length, address, port);
}

/* Copies queued socket bytes without consuming them. */
int64_t orb_socket_peek(uint64_t token, void *data, size_t length) {
    uint64_t id;
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(58, id, (uintptr_t)data, length, 0);
}

int64_t orb_socket_set_ttl(uint64_t token, uint32_t ttl) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(61, id, ttl, 0, 0);
}

int64_t orb_socket_get_ttl(uint64_t token) {
    uint64_t id;
    if (socket_decode(token, 0, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(62, id, 0, 0, 0);
}

int64_t orb_socket_udp_set_ttl(uint64_t token, uint32_t ttl) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(63, id, ttl, 0, 0);
}

int64_t orb_socket_udp_get_ttl(uint64_t token) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(64, id, 0, 0, 0);
}

int64_t orb_socket_join_multicast(uint64_t token, uint32_t group, uint32_t interface_address) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(65, id, group, interface_address, 0);
}

int64_t orb_socket_leave_multicast(uint64_t token, uint32_t group, uint32_t interface_address) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(66, id, group, interface_address, 0);
}

int64_t orb_socket_set_multicast_loop(uint64_t token, uint32_t enabled) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(67, id, enabled, 0, 0);
}

int64_t orb_socket_get_multicast_loop(uint64_t token) {
    uint64_t id;
    if (socket_decode(token, 1, &id) != 0) return -ORB_FS_BAD_DESCRIPTOR;
    return (int64_t)orb_call(68, id, 0, 0, 0);
}

/* IPv6 TCP and endpoint adapters over the raw ABI ids. */
int64_t orb_socket6_tcp_connect(const void *local, const void *peer, uint32_t ttl) {
    if (local == NULL || peer == NULL || ttl > 255) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(103, (uintptr_t)local, (uintptr_t)peer, ttl, 0);
}

int64_t orb_socket6_tcp_listen(const void *local) {
    if (local == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(104, (uintptr_t)local, 0, 0, 0);
}

int64_t orb_socket6_local_id(uint64_t id, void *out) {
    if (out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(105, id, (uintptr_t)out, 0, 0);
}

int64_t orb_socket6_peer_id(uint64_t id, void *out) {
    if (out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(106, id, (uintptr_t)out, 0, 0);
}

int64_t orb_socket6_accept_id(uint64_t id) {
    return (int64_t)orb_call(51, id, 0, 0, 0);
}

int64_t orb_socket6_shutdown_id(uint64_t id, uint32_t directions) {
    if (directions < 1 || directions > 3) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(74, id, directions, 0, 0);
}

int64_t orb_socket6_send_id(uint64_t id, const void *data, size_t length) {
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(21, id, (uintptr_t)data, length, 0);
}

int64_t orb_socket6_read_id(uint64_t id, void *data, size_t length, uint32_t peek) {
    if ((data == NULL && length != 0) || peek > 1) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(75, id, (uintptr_t)data, length, peek);
}

int64_t orb_socket6_poll_id(uint64_t id) {
    return (int64_t)orb_call(93, id, 0, 0, 0);
}

int64_t orb_socket6_close_id(uint64_t id) {
    return (int64_t)orb_call(23, id, 0, 0, 0);
}

int64_t orb_socket6_udp_bind(const void *local) {
    if (local == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(107, (uintptr_t)local, 0, 0, 0);
}

int64_t orb_socket6_udp_connect(uint64_t id, const void *peer) {
    if (peer == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(108, id, (uintptr_t)peer, 0, 0);
}

int64_t orb_socket6_sendto_id(uint64_t id, const void *data, size_t length,
                              const void *destination) {
    if ((data == NULL && length != 0) || destination == NULL || length > 1472)
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(109, id, (uintptr_t)data, length,
                             (uintptr_t)destination);
}

int64_t orb_socket6_recv_id(uint64_t id, void *data, size_t length,
                            void *source) {
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(110, id, (uintptr_t)data, length,
                             (uintptr_t)source);
}

int64_t orb_socket6_peek_id(uint64_t id, void *data, size_t length,
                            void *source) {
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(111, id, (uintptr_t)data, length,
                             (uintptr_t)source);
}

int64_t orb_socket6_udp_poll_id(uint64_t id) {
    return (int64_t)orb_call(94, id, 0, 0, 0);
}

int64_t orb_socket6_udp_close_id(uint64_t id) {
    return (int64_t)orb_call(56, id, 0, 0, 0);
}

/* Console input: drains the PS/2 controller and copies pending ASCII. */
int64_t orb_stdin_read(void *buffer, size_t capacity) {
    if (buffer == NULL && capacity != 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(69, (uintptr_t)buffer, capacity, 0, 0);
}

/* Packed argv/environment for the current process; see PROCESS_START. */
uint64_t orb_process_start(uint64_t section, void *buffer, uint64_t capacity) {
    if (section > 2 || (buffer == NULL && capacity != 0)) return UINT64_MAX;
    return orb_call(47, section, (uintptr_t)buffer, capacity, 0);
}

/* Run a child package synchronously and return its exit code or a negative
 * status. arguments is packed NUL-terminated argv with argv[0] first. */
int64_t orb_process_spawn(const void *path, size_t path_len,
                          const void *arguments, size_t arguments_len) {
    if (path == NULL || path_len == 0 || path_len > 4096
        || (arguments == NULL && arguments_len != 0)) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(48, (uintptr_t)path, path_len,
                             (uintptr_t)arguments, arguments_len);
}

uint32_t orb_process_id(void) {
    return (uint32_t)orb_call(71, 0, 0, 0, 0);
}

uint32_t orb_process_uid(void) {
    return (uint32_t)orb_call(100, 0, 0, 0, 0);
}

uint32_t orb_process_gid(void) {
    return (uint32_t)orb_call(101, 0, 0, 0, 0);
}

int64_t orb_process_set_identity(uint32_t uid, uint32_t gid) {
    return (int64_t)orb_call(102, uid, gid, 0, 0);
}

int64_t orb_process_spawn_ex(const void *path, size_t path_len,
                             const void *packet, size_t size) {
    if (!path || !path_len || path_len > 4096 || !packet || size < 12 || size > 69644)
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(72, (uintptr_t)path, path_len, (uintptr_t)packet, size);
}

/* Captured output of the most recent child; see PROCESS_CHILD_OUTPUT. */
uint64_t orb_process_child_output(uint64_t section, void *buffer, uint64_t capacity) {
    if (section > 1 || (buffer == NULL && capacity != 0)) return UINT64_MAX;
    return orb_call(49, section, (uintptr_t)buffer, capacity, 0);
}


int orb_fd_write_available(void) {
    return orb_call(ORB_FD_WRITE_CAPS, 0, 0, 0, 0) == ORB_FD_WRITE_V1;
}

int64_t orb_fd_create(const char *path, size_t len) {
    if (!orb_fd_write_available()) return -ORB_FS_UNSUPPORTED;
    if (path == NULL || len == 0 || len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t token = (int64_t)orb_call(ORB_FD_CREATE, (uintptr_t)path, len, 0, 0);
    if (token > 0 || (token < 0 && token >= -ORB_FS_PERMISSION_DENIED)) return token;
    return -ORB_FS_IO_ERROR;
}

int64_t orb_fd_create_new(const char *path, size_t len) {
    if (!orb_fd_write_available()) return -ORB_FS_UNSUPPORTED;
    if (path == NULL || len == 0 || len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t token = (int64_t)orb_call(ORB_FD_CREATE, (uintptr_t)path, len, 1, 0);
    if (token > 0 || (token < 0 && token >= -ORB_FS_ALREADY_EXISTS)) return token;
    return -ORB_FS_IO_ERROR;
}

/* Append an existing file only; never create or truncate by implication. */
int64_t orb_std_fd_append(const void *path, size_t len) {
    if (orb_call(ORB_FD_APPEND_CAPS, 0, 0, 0, 0) != ORB_FD_APPEND_V1) return -ORB_FS_UNSUPPORTED;
    if (path == NULL || len == 0 || len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t token = (int64_t)orb_call(ORB_FD_APPEND, (uintptr_t)path, len, 0, 0);
    if (token > 0 || (token < 0 && token >= -ORB_FS_PERMISSION_DENIED)) return token;
    return -ORB_FS_IO_ERROR;
}

int orb_fd_append_create_available(void) {
    return orb_call(ORB_FD_APPEND_CREATE_CAPS, 0, 0, 0, 0) == ORB_FD_APPEND_CREATE_V1;
}

int64_t orb_fd_append_create(const char *path, size_t len) {
    if (!orb_fd_append_create_available()) return -ORB_FS_UNSUPPORTED;
    if (path == NULL || len == 0 || len > 4096) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t token = (int64_t)orb_call(ORB_FD_APPEND_CREATE, (uintptr_t)path, len, 0, 0);
    if (token > 0 || (token < 0 && token >= -ORB_FS_PERMISSION_DENIED)) return token;
    return -ORB_FS_IO_ERROR;
}

int64_t orb_fd_write_position(uint64_t token) {
    if (!orb_fd_append_create_available()) return -ORB_FS_UNSUPPORTED;
    const int64_t result = (int64_t)orb_call(ORB_FD_WRITE_POSITION, token, 0, 0, 0);
    return result >= -ORB_FS_PERMISSION_DENIED ? result : -ORB_FS_IO_ERROR;
}

int64_t orb_fd_write(uint64_t token, const void *data, size_t len) {
    if (!orb_fd_write_available()) return -ORB_FS_UNSUPPORTED;
    if ((data == NULL && len != 0) || len > 65536) return -ORB_FS_INVALID_ARGUMENT;
    const int64_t count = (int64_t)orb_call(ORB_FD_WRITE, token, (uintptr_t)data, len, 0);
    if ((count >= 0 && (uint64_t)count <= len) ||
        (count < 0 && count >= -ORB_FS_PERMISSION_DENIED)) return count;
    return -ORB_FS_IO_ERROR;
}

/* Keep the entry points used by the pinned upstream Rust std. */
int64_t orb_std_fd_create(const void *path, size_t len) {
    return orb_fd_create(path, len);
}

int64_t orb_std_fd_write(uint64_t token, const void *data, size_t len) {
    return orb_fd_write(token, data, len);
}

int64_t orb_acl_get(const char *path, void *buffer, size_t capacity) {
    if (path == NULL || (buffer == NULL && capacity != 0))
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(112, (uintptr_t)path, strlen(path),
                             (uintptr_t)buffer, capacity);
}

int64_t orb_acl_set(const char *path, const void *entries, size_t count) {
    if (path == NULL || (entries == NULL && count != 0) || count > 64)
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(113, (uintptr_t)path, strlen(path),
                             (uintptr_t)entries, count);
}

int64_t orb_acl_get_default(const char *path, void *buffer, size_t capacity) {
    if (path == NULL || (buffer == NULL && capacity != 0))
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(115, (uintptr_t)path, strlen(path),
                             (uintptr_t)buffer, capacity);
}

int64_t orb_acl_set_default(const char *path, const void *entries, size_t count) {
    if (path == NULL || (entries == NULL && count != 0) || count > 64)
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(116, (uintptr_t)path, strlen(path),
                             (uintptr_t)entries, count);
}

int64_t orb_cap_get(const char *path, uint64_t *bits) {
    if (path == NULL || bits == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(117, (uintptr_t)path, strlen(path),
                             (uintptr_t)bits, 8);
}

int64_t orb_cap_set(const char *path, uint64_t bits) {
    if (path == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(118, (uintptr_t)path, strlen(path),
                             (uintptr_t)&bits, 0);
}

int64_t orb_cap_get_proc(uint64_t *bits) {
    if (bits == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(119, (uintptr_t)bits, 8, 0, 0);
}

int64_t orb_cap_set_proc(uint64_t bits) {
    return (int64_t)orb_call(120, (uintptr_t)&bits, 8, 0, 0);
}

int64_t orb_cap_get_sets(const char *path, struct orb_cap_sets *sets) {
    if (path == NULL || sets == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(129, (uintptr_t)path, strlen(path),
                             (uintptr_t)sets, sizeof *sets);
}

int64_t orb_cap_set_sets(const char *path, const struct orb_cap_sets *sets) {
    if (path == NULL || sets == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(130, (uintptr_t)path, strlen(path),
                             (uintptr_t)sets, sizeof *sets);
}

int64_t orb_cap_get_proc_sets(struct orb_cap_sets *sets) {
    if (sets == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(131, (uintptr_t)sets, sizeof *sets, 0, 0);
}

int64_t orb_cap_set_proc_sets(const struct orb_cap_sets *sets) {
    if (sets == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(132, (uintptr_t)sets, sizeof *sets, 0, 0);
}

int64_t orb_cap_get_bounding(uint64_t *bits) {
    if (bits == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(159, (uintptr_t)bits, 8, 0, 0);
}

int64_t orb_cap_drop_bounding(int capability) {
    if (capability < 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(160, (uint64_t)capability, 0, 0, 0);
}

int64_t orb_cap_get_ambient(uint64_t *bits) {
    if (bits == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(161, (uintptr_t)bits, 8, 0, 0);
}

int64_t orb_cap_ambient_raise(int capability) {
    if (capability < 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(162, (uint64_t)capability, 0, 0, 0);
}

int64_t orb_cap_ambient_lower(int capability) {
    if (capability < 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(163, (uint64_t)capability, 0, 0, 0);
}

int64_t orb_cap_ambient_clear(void) {
    return (int64_t)orb_call(164, 0, 0, 0, 0);
}

int64_t orb_dns_resolve_host(const char *name, size_t length, void *out,
                             size_t capacity) {
    if (name == NULL || length == 0 || (out == NULL && capacity != 0))
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(133, (uintptr_t)name, length,
                             (uintptr_t)out, capacity);
}

int64_t orb_dns_resolve_ptr(uint32_t address, void *out, size_t capacity) {
    if (out == NULL || capacity == 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(134, address, 0, (uintptr_t)out, capacity);
}

int64_t orb_dns_resolve_ptr6(const void *address, void *out, size_t capacity) {
    if (address == NULL || out == NULL || capacity == 0)
        return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(158, (uintptr_t)address, 16, (uintptr_t)out, capacity);
}

int64_t orb_pipe_create(void) {
    return (int64_t)orb_call(135, 0, 0, 0, 0);
}

int64_t orb_pipe_read(uint32_t id, void *out, size_t capacity) {
    if (out == NULL && capacity != 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(136, id, (uintptr_t)out, capacity, 0);
}

int64_t orb_pipe_write(uint32_t id, const void *data, size_t length) {
    if (data == NULL && length != 0) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(137, id, (uintptr_t)data, length, 0);
}

int64_t orb_pipe_close(uint32_t id, int write_end) {
    return (int64_t)orb_call(138, id, write_end != 0, 0, 0);
}

int64_t orb_pipe_status(uint32_t id) {
    return (int64_t)orb_call(139, id, 0, 0, 0);
}

int64_t orb_process_clone_selftest(void) {
    return (int64_t)orb_call(141, 0, 0, 0, 0);
}

int64_t orb_process_control(unsigned op, int32_t a, uint32_t b, uint32_t c, uint32_t flags) {
    return (int64_t)orb_call(op, (uint64_t)(int64_t)a, b, c, flags);
}

int64_t orb_process_fork(void) {
    return (int64_t)orb_call(142, 0, 0, 0, 0);
}

int64_t orb_process_exec(const void *path, size_t path_len,
                         const void *packet, size_t packet_len) {
    if (path == NULL || packet == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(143, (uintptr_t)path, path_len,
                             (uintptr_t)packet, packet_len);
}

int64_t orb_process_signal_entry(uintptr_t entry, uintptr_t stack_top) {
    return (int64_t)orb_call(165, (uint64_t)entry, (uint64_t)stack_top, 0, 0);
}

int64_t orb_process_signal_return(void) {
    return (int64_t)orb_call(166, 0, 0, 0, 0);
}

int64_t orb_process_alarm(uint64_t deadline_ms) {
    return (int64_t)orb_call(167, deadline_ms, 0, 0, 0);
}

int64_t orb_process_wait(int32_t pid, int options, uint32_t *status) {
    if (status == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(140, (uintptr_t)(intptr_t)pid, (uint32_t)options,
                             (uintptr_t)status, 0);
}

int64_t orb_ipv6_link_local(void *address) {
    if (address == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(114, (uintptr_t)address, 16, 0, 0);
}

int64_t orb_ipv6_global(void *address) {
    if (address == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(121, (uintptr_t)address, 16, 0, 0);
}

int64_t orb_ipv6_router_solicit(void) {
    return (int64_t)orb_call(122, 0, 0, 0, 0);
}

int64_t orb_process_credentials(uint32_t out[6]) {
    if (out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(123, (uintptr_t)out, 24, 0, 0);
}

int64_t orb_process_setresuid(uint32_t real, uint32_t effective, uint32_t saved) {
    return (int64_t)orb_call(124, real, effective, saved, 0);
}

int64_t orb_process_setresgid(uint32_t real, uint32_t effective, uint32_t saved) {
    return (int64_t)orb_call(125, real, effective, saved, 0);
}

int64_t orb_cpu_count(void) {
    return (int64_t)orb_call(126, 0, 0, 0, 0);
}

int64_t orb_socket6_join_multicast(uint64_t id, const void *group) {
    if (group == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(127, id, (uintptr_t)group, 0, 0);
}

int64_t orb_socket6_leave_multicast(uint64_t id, const void *group) {
    if (group == NULL) return -ORB_FS_INVALID_ARGUMENT;
    return (int64_t)orb_call(128, id, (uintptr_t)group, 0, 0);
}

/* Preserve the entire versioned reply, including unexpected legacy codes. */
uint64_t orb_c_random_request(void *output, size_t length, uint64_t version) {
    return orb_call(185, (uintptr_t)output, length, version, 0);
}
