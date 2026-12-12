/* AF_INET6 TCP facade over the loopback IPv6 stack.
 *
 * Logical fds live in ORB_SOCKET6_FD_BASE and map to raw kernel endpoint
 * ids. UDP6, non-loopback IPv6 and IPv6 socket options are not exposed yet. */
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <errno.h>
#include <string.h>
#include "orbita.h"

struct posix_socket6 {
    int used;
    int type;
    uint64_t id;
    int bound;
    unsigned char local[18];
    int peer_set;
    unsigned char peer[18];
};

static struct posix_socket6 sockets6[ORB_SOCKET6_SLOTS];
static uint16_t next_ephemeral6 = 49152;

static int slot_for_fd(int fd) {
    if (fd < (int)ORB_SOCKET6_FD_BASE
        || fd >= (int)(ORB_SOCKET6_FD_BASE + ORB_SOCKET6_SLOTS))
        return -1;
    return fd - (int)ORB_SOCKET6_FD_BASE;
}

static int fd_for_slot(int slot) {
    return (int)ORB_SOCKET6_FD_BASE + slot;
}

int orb_socket6_is_fd(int fd) {
    return slot_for_fd(fd) >= 0;
}

static uint16_t ephemeral_port6(void) {
    const uint16_t port = next_ephemeral6++;
    if (next_ephemeral6 < 49152) next_ephemeral6 = 49152;
    return port;
}

static int error_status(int64_t status) {
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOTCONN;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_BUSY: return EAGAIN;
        default: return EIO;
    }
}

static int parse6(const struct sockaddr *addr, socklen_t length,
                  unsigned char out[18]) {
    if (addr == NULL || length < sizeof(struct sockaddr_in6)
        || addr->sa_family != AF_INET6) {
        errno = EINVAL;
        return -1;
    }
    const struct sockaddr_in6 *in = (const struct sockaddr_in6 *)addr;
    memcpy(out, in->sin6_addr.s6_addr, 16);
    out[16] = (unsigned char)(ntohs(in->sin6_port) >> 8);
    out[17] = (unsigned char)ntohs(in->sin6_port);
    return 0;
}

static int fill6(const unsigned char endpoint[18], struct sockaddr *addr,
                 socklen_t *length) {
    if (addr == NULL) return 0;
    if (length == NULL || *length < sizeof(struct sockaddr_in6)) {
        errno = EINVAL;
        return -1;
    }
    struct sockaddr_in6 *in = (struct sockaddr_in6 *)addr;
    memset(in, 0, sizeof *in);
    in->sin6_family = AF_INET6;
    in->sin6_port = htons((uint16_t)(((uint16_t)endpoint[16] << 8) | endpoint[17]));
    memcpy(in->sin6_addr.s6_addr, endpoint, 16);
    *length = sizeof *in;
    return 0;
}

static int is_loopback6(const unsigned char address[16]) {
    for (int i = 0; i < 15; ++i)
        if (address[i] != 0) return 0;
    return address[15] == 1;
}

int orb_socket6_create(int type) {
    if (type != SOCK_STREAM) {
        errno = ENOTSUP;
        return -1;
    }
    for (int slot = 0; slot < ORB_SOCKET6_SLOTS; ++slot) {
        if (!sockets6[slot].used) {
            memset(&sockets6[slot], 0, sizeof sockets6[slot]);
            sockets6[slot].used = 1;
            sockets6[slot].type = type;
            return fd_for_slot(slot);
        }
    }
    errno = EMFILE;
    return -1;
}

int orb_socket6_bind(int sockfd, const struct sockaddr *addr, socklen_t addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    if (sockets6[slot].bound || sockets6[slot].id != 0) {
        errno = EINVAL;
        return -1;
    }
    if (parse6(addr, addrlen, sockets6[slot].local) != 0) return -1;
    sockets6[slot].bound = 1;
    return 0;
}

int orb_socket6_listen(int sockfd, int backlog) {
    (void)backlog;
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].type != SOCK_STREAM) {
        errno = EINVAL;
        return -1;
    }
    if (sockets6[slot].id != 0) {
        errno = EINVAL;
        return -1;
    }
    if (!sockets6[slot].bound) {
        memset(sockets6[slot].local, 0, 16);
        const uint16_t port = ephemeral_port6();
        sockets6[slot].local[16] = (unsigned char)(port >> 8);
        sockets6[slot].local[17] = (unsigned char)port;
        sockets6[slot].bound = 1;
    }
    const int64_t id = orb_socket6_tcp_listen(sockets6[slot].local);
    if (id <= 0) {
        errno = error_status(id);
        return -1;
    }
    sockets6[slot].id = (uint64_t)id;
    return 0;
}

int orb_socket6_connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    if (sockets6[slot].id != 0 || sockets6[slot].peer_set) {
        errno = EISCONN;
        return -1;
    }
    unsigned char peer[18];
    if (parse6(addr, addrlen, peer) != 0) return -1;
    unsigned char local[18];
    if (sockets6[slot].bound) {
        memcpy(local, sockets6[slot].local, 18);
    } else if (is_loopback6(peer)) {
        memset(local, 0, 16);
        local[15] = 1;
        local[16] = 0;
        local[17] = 0;
    } else {
        memset(local, 0, 18);
    }
    const int64_t id = orb_socket6_tcp_connect(local, peer, 64);
    if (id <= 0) {
        errno = error_status(id);
        return -1;
    }
    sockets6[slot].id = (uint64_t)id;
    memcpy(sockets6[slot].peer, peer, 18);
    sockets6[slot].peer_set = 1;
    return 0;
}

int orb_socket6_accept(int sockfd, struct sockaddr *addr, socklen_t *addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0) {
        errno = EINVAL;
        return -1;
    }
    const int64_t child = orb_socket6_accept_id(sockets6[slot].id);
    if (child == 0) {
        errno = EAGAIN;
        return -1;
    }
    if (child < 0) {
        errno = error_status(child);
        return -1;
    }
    int child_slot = -1;
    for (int i = 0; i < ORB_SOCKET6_SLOTS; ++i) {
        if (!sockets6[i].used) {
            child_slot = i;
            break;
        }
    }
    if (child_slot < 0) {
        (void)orb_socket6_close_id((uint64_t)child);
        errno = EMFILE;
        return -1;
    }
    memset(&sockets6[child_slot], 0, sizeof sockets6[child_slot]);
    sockets6[child_slot].used = 1;
    sockets6[child_slot].type = SOCK_STREAM;
    sockets6[child_slot].id = (uint64_t)child;
    unsigned char peer[18];
    if (orb_socket6_peer_id((uint64_t)child, peer) == 18) {
        memcpy(sockets6[child_slot].peer, peer, 18);
        sockets6[child_slot].peer_set = 1;
    }
    if (addr != NULL) {
        unsigned char endpoint[18] = {0};
        if (sockets6[child_slot].peer_set)
            memcpy(endpoint, sockets6[child_slot].peer, 18);
        if (fill6(endpoint, addr, addrlen) != 0) {
            (void)orb_socket6_close(fd_for_slot(child_slot));
            return -1;
        }
    }
    return fd_for_slot(child_slot);
}

int orb_socket6_getsockname(int sockfd, struct sockaddr *addr, socklen_t *addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    unsigned char endpoint[18];
    if (sockets6[slot].bound) {
        memcpy(endpoint, sockets6[slot].local, 18);
    } else if (sockets6[slot].id != 0) {
        if (orb_socket6_local_id(sockets6[slot].id, endpoint) != 18) {
            errno = EBADF;
            return -1;
        }
    } else {
        memset(endpoint, 0, 18);
    }
    return fill6(endpoint, addr, addrlen);
}

int orb_socket6_getpeername(int sockfd, struct sockaddr *addr, socklen_t *addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    unsigned char endpoint[18];
    if (sockets6[slot].peer_set) {
        memcpy(endpoint, sockets6[slot].peer, 18);
    } else if (sockets6[slot].id != 0
               && orb_socket6_peer_id(sockets6[slot].id, endpoint) == 18) {
        memcpy(sockets6[slot].peer, endpoint, 18);
        sockets6[slot].peer_set = 1;
    } else {
        errno = ENOTCONN;
        return -1;
    }
    return fill6(endpoint, addr, addrlen);
}

int orb_socket6_shutdown(int sockfd, int how) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0) {
        errno = ENOTCONN;
        return -1;
    }
    if (how != SHUT_RD && how != SHUT_WR && how != SHUT_RDWR) {
        errno = EINVAL;
        return -1;
    }
    const uint32_t directions = how == SHUT_RD ? 1 : (how == SHUT_WR ? 2 : 3);
    const int64_t result = orb_socket6_shutdown_id(sockets6[slot].id, directions);
    if (result == 0) return 0;
    errno = error_status(result);
    return -1;
}

static int wait6(uint64_t id, int sockfd, int write_side) {
    const int mask = write_side ? 2 : 1;
    for (;;) {
        const int64_t readiness = orb_socket6_poll_id(id);
        if (readiness < 0) {
            errno = error_status(readiness);
            return -1;
        }
        if ((readiness & mask) != 0) return 0;
        if (orb_posix_nonblocking((uint64_t)sockfd)) {
            errno = EAGAIN;
            return -1;
        }
        __asm__ volatile("pause");
    }
}

int64_t orb_socket6_poll(int fd) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0)
        return -ORB_FS_BAD_DESCRIPTOR;
    return orb_socket6_poll_id(sockets6[slot].id);
}

int64_t orb_socket6_read(int fd, void *buffer, size_t count, uint32_t peek) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0)
        return -ORB_FS_BAD_DESCRIPTOR;
    if (wait6(sockets6[slot].id, fd, 0) != 0) return -1;
    const int64_t result =
        orb_socket6_read_id(sockets6[slot].id, buffer, count, peek);
    if (result >= 0) return result;
    errno = error_status(result);
    return -1;
}

int64_t orb_socket6_write(int fd, const void *buffer, size_t count) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0)
        return -ORB_FS_BAD_DESCRIPTOR;
    if (count == 0) return 0;
    if (wait6(sockets6[slot].id, fd, 1) != 0) return -1;
    const int64_t result =
        orb_socket6_send_id(sockets6[slot].id, buffer, count);
    if (result >= 0) return result;
    errno = error_status(result);
    return -1;
}

ssize_t orb_socket6_send(int sockfd, const void *buf, size_t len, int flags) {
    if ((flags & ~(MSG_DONTWAIT | MSG_NOSIGNAL)) != 0) {
        errno = EINVAL;
        return -1;
    }
    return (ssize_t)orb_socket6_write(sockfd, buf, len);
}

ssize_t orb_socket6_recv(int sockfd, void *buf, size_t len, int flags) {
    if ((flags & ~(MSG_PEEK | MSG_DONTWAIT | MSG_NOSIGNAL)) != 0) {
        errno = EINVAL;
        return -1;
    }
    return (ssize_t)orb_socket6_read(sockfd, buf, len,
                                    (flags & MSG_PEEK) ? 1 : 0);
}

int orb_socket6_close(int fd) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    const uint64_t id = sockets6[slot].id;
    memset(&sockets6[slot], 0, sizeof sockets6[slot]);
    if (id != 0) (void)orb_socket6_close_id(id);
    return 0;
}
