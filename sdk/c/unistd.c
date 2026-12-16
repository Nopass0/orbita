/* POSIX-style adapters over the Orbita descriptor ABI. */
#include "unistd.h"
#include "orbita.h"
#include "socket_wait.h"
#include "errno.h"
#include "stdlib.h"
#include "path_internal.h"
#include <limits.h>
#include <string.h>
#include <sys/acl.h>
#include <sys/capability.h>
#include <sys/stat.h>

/* open.c provides the strong implementation; a standalone unistd unit may
 * omit it. */
__attribute__((weak)) void orb_posix_forget(uint64_t token)
{
    (void)token;
}

/* pipe.c provides the strong implementations; standalone units keep these
 * no-op defaults so tests can link read/write/close without pipes. */
__attribute__((weak)) int orb_pipe_is_fd(int fd) { (void)fd; return 0; }
__attribute__((weak)) ssize_t orb_pipe_read_fd(int fd, void *buffer, size_t count)
{
    (void)fd; (void)buffer; (void)count;
    errno = EBADF;
    return -1;
}
__attribute__((weak)) ssize_t orb_pipe_write_fd(int fd, const void *buffer, size_t count)
{
    (void)fd; (void)buffer; (void)count;
    errno = EBADF;
    return -1;
}
__attribute__((weak)) int orb_pipe_close_fd(int fd)
{
    (void)fd;
    errno = EBADF;
    return -1;
}

/* Host units that exercise the path adapters without the full runtime keep
 * these weak fallbacks; packages link the strong runtime.c definitions. */
__attribute__((weak)) int64_t orb_acl_get(const char *path, void *buffer, size_t capacity)
{
    (void)path; (void)buffer; (void)capacity;
    return 0;
}
__attribute__((weak)) int64_t orb_cap_get_proc_sets(struct orb_cap_sets *sets)
{
    if (sets != NULL) {
        sets->permitted = 0;
        sets->effective = 0;
        sets->inheritable = 0;
    }
    return -ORB_FS_UNSUPPORTED;
}

/* Shared mapping of the finite SDK status space onto errno. */
static int descriptor_errno(int64_t status)
{
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        case -ORB_FS_BUSY: return EBUSY;
        default: return EIO;
    }
}

/* Socket reads are nonblocking at the ABI: no queued data maps to EAGAIN. */
static int socket_errno(int64_t status)
{
    switch (status) {
        case -ORB_SOCKET_RESET: return ECONNRESET;
        case -ORB_SOCKET_TIMEOUT: return ETIMEDOUT;
        case -ORB_FS_BUSY: return EAGAIN;
        case -ORB_FS_NOT_FOUND: return ENOTCONN;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        default: return EIO;
    }
}

ssize_t read(int descriptor, void *buffer, size_t count)
{
    if (buffer == NULL && count != 0) {
        errno = EINVAL;
        return -1;
    }
    if (orb_pipe_is_fd(descriptor))
        return orb_pipe_read_fd(descriptor, buffer, count);
    if (descriptor > 0 && orb_socket6_is_fd(descriptor))
        return (ssize_t)orb_socket6_read(descriptor, buffer, count, 0);
    uint64_t token = 0;
    int udp = 0;
    const int socket_kind = descriptor > 0
        ? orb_socket_fd_info((uint64_t)descriptor, &token, &udp) : 0;
    if (socket_kind == 1) {
        if (count == 0) return 0;
        int64_t result;
        const uint64_t deadline = orb_socket_deadline(descriptor, 0);
        if (udp) {
            for (;;) {
                result = orb_socket_udp_recv(token, buffer, count, NULL);
                if (result != -1) break;
                result = socket_wait(descriptor, token, 1, 0, deadline);
                if (result != 0) break;
            }
        } else {
            result = socket_tcp_read(descriptor, token, buffer, count, 0, 0, deadline);
        }
        if (result >= 0) return (ssize_t)result;
        errno = socket_errno(result);
        return -1;
    }
    if (socket_kind == 2) {
        errno = EAGAIN;
        return -1;
    }
    if (socket_kind == 3) {
        errno = EBADF;
        return -1;
    }
    const int64_t result = orb_fd_read((uint64_t)descriptor, buffer, count);
    if (result >= 0) return (ssize_t)result;
    errno = descriptor_errno(result);
    return -1;
}

ssize_t write(int descriptor, const void *buffer, size_t count)
{
    if (buffer == NULL && count != 0) {
        errno = EINVAL;
        return -1;
    }
    if (orb_pipe_is_fd(descriptor))
        return orb_pipe_write_fd(descriptor, buffer, count);
    if (descriptor > 0 && orb_socket6_is_fd(descriptor))
        return (ssize_t)orb_socket6_write(descriptor, buffer, count);
    uint64_t token = 0;
    int udp = 0;
    const int socket_kind = descriptor > 0
        ? orb_socket_fd_info((uint64_t)descriptor, &token, &udp) : 0;
    if (socket_kind == 1) {
        if (udp) {
            if (count > 1472) {
                errno = EMSGSIZE;
                return -1;
            }
            const int64_t result = orb_socket_udp_send(token, buffer, count, NULL);
            if (result >= 0) return (ssize_t)result;
            errno = socket_errno(result);
            return -1;
        }
        if (count == 0) return 0;
        const int64_t result = socket_tcp_write(descriptor, token, buffer, count, 0);
        if (result > 0) return (ssize_t)result;
        if (result == 0) {
            errno = EIO;
            return -1;
        }
        errno = socket_errno(result);
        return -1;
    }
    if (socket_kind == 2) {
        errno = ENOTCONN;
        return -1;
    }
    if (socket_kind == 3) {
        errno = EBADF;
        return -1;
    }
    const int64_t result = orb_fd_write((uint64_t)descriptor, buffer, count);
    if (result >= 0) return (ssize_t)result;
    errno = descriptor_errno(result);
    return -1;
}

int close(int descriptor)
{
    if (orb_pipe_is_fd(descriptor)) {
        if (orb_pipe_close_fd(descriptor) != 0) return -1;
        orb_posix_forget((uint64_t)descriptor);
        return 0;
    }
    if (descriptor > 0 && orb_socket6_is_fd(descriptor)) {
        const int result = orb_socket6_close(descriptor);
        if (result == 0) {
            orb_posix_forget((uint64_t)descriptor);
            return 0;
        }
        return -1;
    }
    if (descriptor > 0) {
        uint64_t token = 0;
        int udp = 0;
        const int kind = orb_socket_fd_info((uint64_t)descriptor, &token, &udp);
        if (kind == 1 || kind == 2) {
            const int result = orb_posix_socket_close_fd(descriptor);
            if (result == 0) {
                orb_posix_forget((uint64_t)descriptor);
                return 0;
            }
            errno = socket_errno(result);
            return -1;
        }
        if (kind == 3) {
            errno = EBADF;
            return -1;
        }
    }
    const int result = orb_fd_close((uint64_t)descriptor);
    if (result == 0) {
        orb_posix_forget((uint64_t)descriptor);
        return 0;
    }
    errno = descriptor_errno(result);
    return -1;
}

int ftruncate(int descriptor, off_t size)
{
    if (descriptor <= 0 || size < 0) {
        errno = descriptor <= 0 ? EBADF : EINVAL;
        return -1;
    }
    const int64_t result = orb_fd_truncate((uint64_t)descriptor, (uint64_t)size);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

int fstat(int descriptor, struct stat *out)
{
    if (descriptor <= 0 || out == NULL) {
        errno = descriptor <= 0 ? EBADF : EINVAL;
        return -1;
    }
    struct orb_stat info;
    const int64_t result = orb_fd_stat((uint64_t)descriptor, &info);
    if (result != 0) {
        errno = descriptor_errno(result);
        return -1;
    }
    if (info.size > INT64_MAX) {
        errno = EOVERFLOW;
        return -1;
    }
    if (info.kind > 1) {
        errno = EIO;
        return -1;
    }
    out->st_mode = (info.kind ? S_IFDIR : S_IFREG) | (info.mode & 07777);
    out->st_size = (off_t)info.size;
    out->st_uid = info.uid;
    out->st_gid = info.gid;
    return 0;
}

int fchmod(int descriptor, mode_t mode)
{
    if (descriptor <= 0) {
        errno = EBADF;
        return -1;
    }
    const int64_t result = orb_fd_chmod((uint64_t)descriptor, mode & 07777);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

int fchown(int descriptor, uid_t owner, gid_t group)
{
    if (descriptor <= 0) {
        errno = EBADF;
        return -1;
    }
    const int64_t result = orb_fd_chown((uint64_t)descriptor, owner, group);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

int fsync(int descriptor)
{
    if (descriptor <= 0) {
        errno = EBADF;
        return -1;
    }
    const int64_t result = orb_fd_fsync((uint64_t)descriptor);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

int fdatasync(int descriptor)
{
    return fsync(descriptor);
}

off_t lseek(int descriptor, off_t offset, int whence)
{
    if (whence != SEEK_SET && whence != SEEK_CUR && whence != SEEK_END) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_fd_seek((uint64_t)descriptor, offset, (unsigned)whence);
    if (result >= 0) return (off_t)result;
    errno = descriptor_errno(result);
    return -1;
}

static unsigned raw_acl_id(const unsigned char *entry)
{
    return (unsigned)entry[4]
        | ((unsigned)entry[5] << 8)
        | ((unsigned)entry[6] << 16)
        | ((unsigned)entry[7] << 24);
}

static unsigned raw_acl_tag(const unsigned char *entry)
{
    return (unsigned)entry[0] | ((unsigned)entry[1] << 8);
}

/* Mirrors crates/orbita-fs/src/memory.rs::acl_permissions. */
static unsigned acl_permissions(const unsigned char *raw, int count,
                                const struct orb_stat *info,
                                uid_t uid, gid_t gid)
{
    if (uid == (uid_t)info->uid) {
        for (int i = 0; i < count; ++i) {
            const unsigned char *entry = raw + i * 8;
            if (raw_acl_tag(entry) == ACL_USER_OBJ)
                return (unsigned)(entry[2] & 7u);
        }
    }
    for (int i = 0; i < count; ++i) {
        const unsigned char *entry = raw + i * 8;
        if (raw_acl_tag(entry) == ACL_USER && raw_acl_id(entry) == (unsigned)uid)
            return (unsigned)(entry[2] & 7u);
    }
    int matched = 0;
    unsigned permissions = 0;
    if (gid == (gid_t)info->gid) {
        for (int i = 0; i < count; ++i) {
            const unsigned char *entry = raw + i * 8;
            if (raw_acl_tag(entry) == ACL_GROUP_OBJ) {
                permissions |= (unsigned)(entry[2] & 7u);
                matched = 1;
            }
        }
    }
    for (int i = 0; i < count; ++i) {
        const unsigned char *entry = raw + i * 8;
        if (raw_acl_tag(entry) == ACL_GROUP && raw_acl_id(entry) == (unsigned)gid) {
            permissions |= (unsigned)(entry[2] & 7u);
            matched = 1;
        }
    }
    if (matched) {
        for (int i = 0; i < count; ++i) {
            const unsigned char *entry = raw + i * 8;
            if (raw_acl_tag(entry) == ACL_MASK)
                return permissions & (unsigned)(entry[2] & 7u);
        }
        return permissions;
    }
    for (int i = 0; i < count; ++i) {
        const unsigned char *entry = raw + i * 8;
        if (raw_acl_tag(entry) == ACL_OTHER)
            return (unsigned)(entry[2] & 7u);
    }
    return 0;
}

static int access_identities(int effective, uid_t *uid, gid_t *gid)
{
    uint32_t credentials[6] = {0};
    if (orb_process_credentials(credentials) != 0) {
        credentials[0] = 0;
        credentials[1] = 0;
        credentials[2] = 0;
        credentials[3] = 0;
    }
    *uid = (uid_t)credentials[effective ? 0 : 2];
    *gid = (gid_t)credentials[effective ? 1 : 3];
    return 0;
}

static int access_has_dac_override(void)
{
    struct orb_cap_sets sets = {0};
    if (orb_cap_get_proc_sets(&sets) != 0) return 0;
    return (sets.effective & ((uint64_t)1 << CAP_DAC_OVERRIDE)) != 0;
}

int orb_access_path(const char *path, int mode, int use_effective, int nofollow)
{
    if (path == NULL || (mode & ~(F_OK | X_OK | W_OK | R_OK)) != 0) {
        errno = EINVAL;
        return -1;
    }
    if (path[0] == '\0') {
        errno = ENOENT;
        return -1;
    }
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    const int64_t result = nofollow
        ? orb_std_lstat(absolute, strlen(absolute), &info)
        : orb_std_stat(absolute, strlen(absolute), &info);
    if (result != 0) {
        errno = descriptor_errno(result);
        return -1;
    }
    if (mode == F_OK) return 0;

    uid_t uid = 0;
    gid_t gid = 0;
    access_identities(use_effective, &uid, &gid);
    if (uid == 0 || access_has_dac_override()) return 0;

    unsigned bits = 0;
    int have_acl = 0;
    if (info.kind != 2) {
        const int64_t count = orb_acl_get(absolute, NULL, 0);
        if (count > 0) {
            if (count > 64) {
                errno = ERANGE;
                return -1;
            }
            unsigned char raw[64 * 8];
            const int64_t loaded = orb_acl_get(absolute, raw, (size_t)count);
            if (loaded < 0) {
                if (loaded != -ORB_FS_UNSUPPORTED) {
                    errno = descriptor_errno(loaded);
                    return -1;
                }
            } else if (loaded > 0) {
                bits = acl_permissions(raw, (int)loaded, &info, uid, gid);
                have_acl = 1;
            }
        } else if (count < 0 && count != -ORB_FS_UNSUPPORTED) {
            errno = descriptor_errno(count);
            return -1;
        }
    }
    if (!have_acl) {
        const unsigned shift = (info.uid == uid) ? 6u
            : ((info.gid == gid) ? 3u : 0u);
        bits = (info.mode >> shift) & 7u;
    }
    if (((unsigned)mode & bits) != (unsigned)mode) {
        errno = EACCES;
        return -1;
    }
    return 0;
}

int access(const char *path, int mode)
{
    return orb_access_path(path, mode, 0, 0);
}

pid_t getpid(void)
{
    return (pid_t)orb_process_id();
}

uid_t getuid(void)
{
    uint32_t credentials[6] = {0};
    if (orb_process_credentials(credentials) != 0) return 0;
    return (uid_t)credentials[2];
}

uid_t geteuid(void)
{
    uint32_t credentials[6] = {0};
    if (orb_process_credentials(credentials) != 0) return 0;
    return (uid_t)credentials[0];
}

gid_t getgid(void)
{
    uint32_t credentials[6] = {0};
    if (orb_process_credentials(credentials) != 0) return 0;
    return (gid_t)credentials[3];
}

gid_t getegid(void)
{
    uint32_t credentials[6] = {0};
    if (orb_process_credentials(credentials) != 0) return 0;
    return (gid_t)credentials[1];
}

int getresuid(uid_t *real, uid_t *effective, uid_t *saved)
{
    uint32_t credentials[6] = {0};
    const int64_t result = orb_process_credentials(credentials);
    if (result != 0) {
        errno = descriptor_errno(result);
        return -1;
    }
    if (real) *real = (uid_t)credentials[2];
    if (effective) *effective = (uid_t)credentials[0];
    if (saved) *saved = (uid_t)credentials[4];
    return 0;
}

int getresgid(gid_t *real, gid_t *effective, gid_t *saved)
{
    uint32_t credentials[6] = {0};
    const int64_t result = orb_process_credentials(credentials);
    if (result != 0) {
        errno = descriptor_errno(result);
        return -1;
    }
    if (real) *real = (gid_t)credentials[3];
    if (effective) *effective = (gid_t)credentials[1];
    if (saved) *saved = (gid_t)credentials[5];
    return 0;
}

static int identity_error(int64_t result)
{
    if (result == 0) return 0;
    errno = result == -ORB_FS_PERMISSION_DENIED
        ? EPERM : descriptor_errno(result);
    return -1;
}

int setresuid(uid_t real, uid_t effective, uid_t saved)
{
    return identity_error(orb_process_setresuid(real, effective, saved));
}

int setresgid(gid_t real, gid_t effective, gid_t saved)
{
    return identity_error(orb_process_setresgid(real, effective, saved));
}

int setuid(uid_t uid)
{
    uid_t real = 0, effective = 0, saved = 0;
    if (getresuid(&real, &effective, &saved) != 0) return -1;
    if (effective == 0) return setresuid(uid, uid, uid);
    if (uid != real && uid != saved) {
        errno = EPERM;
        return -1;
    }
    return setresuid(UINT32_MAX, uid, UINT32_MAX);
}

int seteuid(uid_t uid)
{
    uid_t real = 0, effective = 0, saved = 0;
    if (getresuid(&real, &effective, &saved) != 0) return -1;
    if (effective != 0 && uid != real && uid != saved && uid != effective) {
        errno = EPERM;
        return -1;
    }
    return setresuid(UINT32_MAX, uid, UINT32_MAX);
}

int setgid(gid_t gid)
{
    gid_t real = 0, effective = 0, saved = 0;
    if (getresgid(&real, &effective, &saved) != 0) return -1;
    if (effective == 0) return setresgid(gid, gid, gid);
    if (gid != real && gid != saved) {
        errno = EPERM;
        return -1;
    }
    return setresgid(UINT32_MAX, gid, UINT32_MAX);
}

int setegid(gid_t gid)
{
    gid_t real = 0, effective = 0, saved = 0;
    if (getresgid(&real, &effective, &saved) != 0) return -1;
    if (effective != 0 && gid != real && gid != saved && gid != effective) {
        errno = EPERM;
        return -1;
    }
    return setresgid(UINT32_MAX, gid, UINT32_MAX);
}

int isatty(int descriptor)
{
    (void)descriptor;
    return 0;
}

void _exit(int status)
{
    _Exit(status);
}

extern uint64_t orb_std_millis(void);

extern void orb_signal_poll(void) __attribute__((weak));

unsigned sleep(unsigned seconds)
{
    if (seconds == 0) return 0;

    /* A tick can arrive immediately after sampling; allow one extra tick
     * rather than confirming an interval rounded down at its start. */
    const uint64_t delay = (uint64_t)seconds * 1000 + 1;
    const uint64_t start = orb_std_millis();
    uint64_t last = start;
    unsigned stalled = 0;

    for (;;) {
        const uint64_t now = orb_std_millis();
        if (now < last) return seconds;
        const uint64_t elapsed = now - start;
        if (elapsed >= delay) return 0;
        if (now > last) {
            if (orb_signal_poll) orb_signal_poll();
            last = now;
            stalled = 0;
        } else if (++stalled > 100000) {
            const uint64_t pending_ms = delay - elapsed;
            /* Rounding the guarded interval can exceed the original request. */
            const uint64_t pending_sec = (pending_ms + 999) / 1000;
            return pending_sec < seconds ? (unsigned)pending_sec : seconds;
        }
        __asm__ volatile("pause");
    }
}
