/* AF_INET6 TCP facade over the loopback IPv6 stack.
 *
 * Logical fds live in ORB_SOCKET6_FD_BASE and map to raw kernel endpoint
 * ids. UDP6, non-loopback IPv6 and IPv6 socket options are not exposed yet. */
#include <sys/socket.h>
#include <sys/time.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#include <errno.h>
#include <string.h>
#include "orbita.h"

extern uint64_t orb_std_millis(void);

struct posix_socket6 {
    int used;
    int type;
    uint64_t id;
    int bound;
    unsigned char local[18];
    int peer_set;
    unsigned char peer[18];
    int reuseaddr;
    int listening;
    struct timeval recv_timeout;
    struct timeval send_timeout;
};

static struct posix_socket6 sockets6[ORB_SOCKET6_SLOTS];
static uint16_t next_ephemeral6 = 49152;

static int is_udp6(uint64_t id) {
    return (id & (UINT64_C(1) << 30)) != 0;
}

static int64_t poll_id6(uint64_t id) {
    return is_udp6(id) ? orb_socket6_udp_poll_id(id) : orb_socket6_poll_id(id);
}

static int wait6(uint64_t id, int sockfd, int write_side,
                 const struct timeval *timeout);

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
    if (type != SOCK_STREAM && type != SOCK_DGRAM) {
        errno = EINVAL;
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
    if (sockets6[slot].local[16] == 0 && sockets6[slot].local[17] == 0) {
        const uint16_t port = ephemeral_port6();
        sockets6[slot].local[16] = (unsigned char)(port >> 8);
        sockets6[slot].local[17] = (unsigned char)port;
    }
    if (sockets6[slot].type == SOCK_DGRAM) {
        const int64_t id = orb_socket6_udp_bind(sockets6[slot].local);
        if (id <= 0) {
            errno = error_status(id);
            return -1;
        }
        sockets6[slot].id = (uint64_t)id;
    }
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
    sockets6[slot].listening = 1;
    return 0;
}

int orb_socket6_connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    if (sockets6[slot].peer_set
        || (sockets6[slot].type == SOCK_STREAM && sockets6[slot].id != 0)) {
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
    if (sockets6[slot].type == SOCK_DGRAM) {
        if (sockets6[slot].id == 0) {
            const uint16_t port = ephemeral_port6();
            local[16] = (unsigned char)(port >> 8);
            local[17] = (unsigned char)port;
            const int64_t id = orb_socket6_udp_bind(local);
            if (id <= 0) {
                errno = error_status(id);
                return -1;
            }
            sockets6[slot].id = (uint64_t)id;
        }
        if (orb_socket6_udp_connect(sockets6[slot].id, peer) != 0) {
            errno = ENOTCONN;
            return -1;
        }
        memcpy(sockets6[slot].local, local, 18);
        sockets6[slot].bound = 1;
    } else {
        const int64_t id = orb_socket6_tcp_connect(local, peer, 64);
        if (id <= 0) {
            errno = error_status(id);
            return -1;
        }
        sockets6[slot].id = (uint64_t)id;
    }
    memcpy(sockets6[slot].peer, peer, 18);
    sockets6[slot].peer_set = 1;
    return 0;
}

int orb_socket6_accept(int sockfd, struct sockaddr *addr, socklen_t *addrlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used
        || sockets6[slot].type != SOCK_STREAM || sockets6[slot].id == 0) {
        errno = EINVAL;
        return -1;
    }
    int64_t child;
    for (;;) {
        child = orb_socket6_accept_id(sockets6[slot].id);
        if (child > 0) break;
        if (child < 0) {
            errno = error_status(child);
            return -1;
        }
        if (wait6(sockets6[slot].id, sockfd, 0,
                  &sockets6[slot].recv_timeout) != 0) return -1;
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
    if (slot < 0 || !sockets6[slot].used) {
        errno = ENOTCONN;
        return -1;
    }
    if (sockets6[slot].type == SOCK_DGRAM) return 0;
    if (sockets6[slot].id == 0) {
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

static int wait6(uint64_t id, int sockfd, int write_side,
                 const struct timeval *timeout) {
    const int mask = write_side ? 2 : 1;
    int has_deadline = timeout != NULL
        && (timeout->tv_sec != 0 || timeout->tv_usec != 0);
    uint64_t deadline = 0;
    if (has_deadline)
        deadline = orb_std_millis() + (uint64_t)timeout->tv_sec * 1000u
            + (uint64_t)timeout->tv_usec / 1000u;
    for (;;) {
        const int64_t readiness = poll_id6(id);
        if (readiness < 0) {
            errno = error_status(readiness);
            return -1;
        }
        if ((readiness & mask) != 0) return 0;
        if (orb_posix_nonblocking((uint64_t)sockfd)) {
            errno = EAGAIN;
            return -1;
        }
        if (has_deadline && orb_std_millis() >= deadline) {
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
    return poll_id6(sockets6[slot].id);
}

int64_t orb_socket6_read(int fd, void *buffer, size_t count, uint32_t peek) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0)
        return -ORB_FS_BAD_DESCRIPTOR;
    if (wait6(sockets6[slot].id, fd, 0, &sockets6[slot].recv_timeout) != 0)
        return -1;
    int64_t result;
    if (sockets6[slot].type == SOCK_DGRAM) {
        result = peek
            ? orb_socket6_peek_id(sockets6[slot].id, buffer, count, NULL)
            : orb_socket6_recv_id(sockets6[slot].id, buffer, count, NULL);
    } else {
        result = orb_socket6_read_id(sockets6[slot].id, buffer, count, peek);
    }
    if (result >= 0) return result;
    errno = error_status(result);
    return -1;
}

int64_t orb_socket6_write(int fd, const void *buffer, size_t count) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0)
        return -ORB_FS_BAD_DESCRIPTOR;
    if (count == 0) return 0;
    if (sockets6[slot].type == SOCK_DGRAM) {
        if (!sockets6[slot].peer_set) {
            errno = EDESTADDRREQ;
            return -1;
        }
        const int64_t result = orb_socket6_sendto_id(
            sockets6[slot].id, buffer, count, sockets6[slot].peer);
        if (result >= 0) return result;
        errno = error_status(result);
        return -1;
    }
    if (wait6(sockets6[slot].id, fd, 1, &sockets6[slot].send_timeout) != 0)
        return -1;
    const int64_t result =
        orb_socket6_send_id(sockets6[slot].id, buffer, count);
    if (result >= 0) return result;
    errno = error_status(result);
    return -1;
}

static int int_option(const void *optval, socklen_t optlen, int *value) {
    if (optval == NULL || optlen < sizeof(int)) {
        errno = EINVAL;
        return -1;
    }
    memcpy(value, optval, sizeof *value);
    return 0;
}

static int timeval_option(const void *optval, socklen_t optlen,
                          struct timeval *value) {
    if (optval == NULL || optlen < sizeof(struct timeval)) {
        errno = EINVAL;
        return -1;
    }
    memcpy(value, optval, sizeof *value);
    if (value->tv_sec < 0 || value->tv_usec < 0
        || value->tv_usec >= 1000000) {
        errno = EINVAL;
        return -1;
    }
    return 0;
}

int orb_socket6_setsockopt(int sockfd, int level, int optname,
                           const void *optval, socklen_t optlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    if (level == IPPROTO_IPV6) {
        if (optname != IPV6_JOIN_GROUP && optname != IPV6_LEAVE_GROUP) {
            errno = ENOPROTOOPT;
            return -1;
        }
        if (optval == NULL || optlen < sizeof(struct ipv6_mreq)) {
            errno = EINVAL;
            return -1;
        }
        const struct ipv6_mreq *request = (const struct ipv6_mreq *)optval;
        const int64_t result = optname == IPV6_JOIN_GROUP
            ? orb_socket6_join_multicast(sockets6[slot].id,
                                         request->ipv6mr_multiaddr.s6_addr)
            : orb_socket6_leave_multicast(sockets6[slot].id,
                                          request->ipv6mr_multiaddr.s6_addr);
        if (result == 0) return 0;
        errno = error_status(result);
        return -1;
    }
    if (level != SOL_SOCKET) {
        errno = ENOPROTOOPT;
        return -1;
    }
    int value;
    switch (optname) {
        case SO_REUSEADDR:
            if (int_option(optval, optlen, &value) != 0) return -1;
            sockets6[slot].reuseaddr = value != 0;
            return 0;
        case SO_KEEPALIVE:
        case SO_OOBINLINE:
            if (int_option(optval, optlen, &value) != 0) return -1;
            return 0;
        case SO_SNDBUF:
        case SO_RCVBUF:
            if (int_option(optval, optlen, &value) != 0) return -1;
            if (value < 1 || value > 65535) {
                errno = EINVAL;
                return -1;
            }
            return 0;
        case SO_RCVTIMEO:
            return timeval_option(optval, optlen, &sockets6[slot].recv_timeout);
        case SO_SNDTIMEO:
            return timeval_option(optval, optlen, &sockets6[slot].send_timeout);
        default:
            errno = ENOPROTOOPT;
            return -1;
    }
}

int orb_socket6_getsockopt(int sockfd, int level, int optname,
                           void *optval, socklen_t *optlen) {
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    if (level != SOL_SOCKET || optval == NULL || optlen == NULL) {
        errno = level == SOL_SOCKET ? EINVAL : ENOPROTOOPT;
        return -1;
    }
    int value = 0;
    if (optname == SO_RCVTIMEO || optname == SO_SNDTIMEO) {
        if (*optlen < sizeof(struct timeval)) {
            errno = EINVAL;
            return -1;
        }
        const struct timeval *timeout = optname == SO_RCVTIMEO
            ? &sockets6[slot].recv_timeout : &sockets6[slot].send_timeout;
        memcpy(optval, timeout, sizeof *timeout);
        *optlen = sizeof *timeout;
        return 0;
    }
    if (*optlen < sizeof(int)) {
        errno = EINVAL;
        return -1;
    }
    switch (optname) {
        case SO_REUSEADDR: value = sockets6[slot].reuseaddr; break;
        case SO_ERROR: value = 0; break;
        case SO_TYPE: value = sockets6[slot].type; break;
        case SO_PROTOCOL:
            value = sockets6[slot].type == SOCK_STREAM ? IPPROTO_TCP : IPPROTO_UDP;
            break;
        case SO_DOMAIN: value = AF_INET6; break;
        case SO_ACCEPTCONN: value = sockets6[slot].listening; break;
        case SO_SNDBUF:
        case SO_RCVBUF: value = 8192; break;
        case SO_KEEPALIVE:
        case SO_OOBINLINE: value = 0; break;
        default:
            errno = ENOPROTOOPT;
            return -1;
    }
    memcpy(optval, &value, sizeof value);
    *optlen = sizeof value;
    return 0;
}

ssize_t orb_socket6_sendto(int sockfd, const void *buf, size_t len, int flags,
                           const struct sockaddr *destination,
                           socklen_t addrlen) {
    if ((flags & ~(MSG_DONTWAIT | MSG_NOSIGNAL)) != 0) {
        errno = EINVAL;
        return -1;
    }
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0) {
        errno = EBADF;
        return -1;
    }
    if (sockets6[slot].type == SOCK_STREAM) {
        if (destination != NULL) {
            errno = EISCONN;
            return -1;
        }
        return (ssize_t)orb_socket6_write(sockfd, buf, len);
    }
    if (len > 1472) {
        errno = EMSGSIZE;
        return -1;
    }
    unsigned char endpoint[18];
    if (destination != NULL) {
        if (parse6(destination, addrlen, endpoint) != 0) return -1;
    } else if (sockets6[slot].peer_set) {
        memcpy(endpoint, sockets6[slot].peer, 18);
    } else {
        errno = EDESTADDRREQ;
        return -1;
    }
    const int64_t result = orb_socket6_sendto_id(
        sockets6[slot].id, buf, len, endpoint);
    if (result >= 0) return (ssize_t)result;
    errno = error_status(result);
    return -1;
}

ssize_t orb_socket6_recvfrom(int sockfd, void *buf, size_t len, int flags,
                             struct sockaddr *source, socklen_t *addrlen) {
    if ((flags & ~(MSG_PEEK | MSG_DONTWAIT | MSG_NOSIGNAL)) != 0) {
        errno = EINVAL;
        return -1;
    }
    const int slot = slot_for_fd(sockfd);
    if (slot < 0 || !sockets6[slot].used || sockets6[slot].id == 0) {
        errno = EBADF;
        return -1;
    }
    if (sockets6[slot].type == SOCK_STREAM) {
        return (ssize_t)orb_socket6_read(sockfd, buf, len,
                                        (flags & MSG_PEEK) ? 1 : 0);
    }
    if (wait6(sockets6[slot].id, sockfd, 0,
              &sockets6[slot].recv_timeout) != 0) return -1;
    unsigned char endpoint[18];
    const int64_t result = (flags & MSG_PEEK)
        ? orb_socket6_peek_id(sockets6[slot].id, buf, len, endpoint)
        : orb_socket6_recv_id(sockets6[slot].id, buf, len, endpoint);
    if (result < 0) {
        errno = error_status(result);
        return -1;
    }
    if (source != NULL && fill6(endpoint, source, addrlen) != 0) return -1;
    return (ssize_t)result;
}

ssize_t orb_socket6_send(int sockfd, const void *buf, size_t len, int flags) {
    return orb_socket6_sendto(sockfd, buf, len, flags, NULL, 0);
}

ssize_t orb_socket6_recv(int sockfd, void *buf, size_t len, int flags) {
    return orb_socket6_recvfrom(sockfd, buf, len, flags, NULL, NULL);
}

int orb_socket6_close(int fd) {
    const int slot = slot_for_fd(fd);
    if (slot < 0 || !sockets6[slot].used) {
        errno = EBADF;
        return -1;
    }
    const uint64_t id = sockets6[slot].id;
    memset(&sockets6[slot], 0, sizeof sockets6[slot]);
    if (id != 0) {
        if (is_udp6(id)) (void)orb_socket6_udp_close_id(id);
        else (void)orb_socket6_close_id(id);
    }
    return 0;
}
