/* POSIX socket facade over the encoded Orbita socket descriptors.
 *
 * socket(2) allocates a logical fd. bind/connect/listen create the kernel
 * endpoint and attach its encoded token; accept(2) allocates a new logical
 * fd for the accepted child. poll/select/read/write/close resolve logical
 * fds through orb_socket_fd_info. */
#include <sys/socket.h>
#include <sys/time.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include "orbita.h"
#include "socket_wait.h"

struct keepalive_settings {
    int enabled, idle, interval, count;
};

struct posix_socket {
    struct keepalive_settings keep;
    int used;
    int type;
    int bound;
    uint32_t address;
    uint16_t port;
    uint64_t token;
    int peer_set;
    uint32_t peer_address;
    uint16_t peer_port;
    struct linger linger;
    int nodelay;
    int rcvbuf;
    int sndbuf;
    int ttl;
    int reuseaddr;
    int oobinline;
    uint64_t timeout_ms[2];
    int listening;
    int connecting;
};

static struct posix_socket sockets[ORB_POSIX_SOCKET_SLOTS];
static uint16_t next_ephemeral = 49152;

static int status_errno(int64_t status)
{
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOTCONN;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        case -ORB_SOCKET_RESET: return ECONNRESET;
        case -ORB_SOCKET_TIMEOUT: return ETIMEDOUT;
        case -ORB_FS_BUSY: return EAGAIN;
        default: return EIO;
    }
}

static int logical_slot(int descriptor)
{
    if (descriptor < (int)ORB_POSIX_SOCKET_FD_BASE
        || descriptor >= (int)(ORB_POSIX_SOCKET_FD_BASE + ORB_POSIX_SOCKET_SLOTS))
        return -1;
    return descriptor - (int)ORB_POSIX_SOCKET_FD_BASE;
}

uint64_t orb_socket_deadline(int fd, int sending)
{
    const int slot = logical_slot(fd);
    if (slot < 0) return 0;
    const uint64_t ms = sockets[slot].timeout_ms[sending != 0];
    if (!ms) return 0;
    const uint64_t now = orb_std_millis();
    return ms > UINT64_MAX - now ? UINT64_MAX : now + ms;
}

static int timeout_option(int fd, int name, const void *input, void *output, socklen_t *size)
{
    const int slot = logical_slot(fd);
    if (slot < 0 || !sockets[slot].used) { errno = EBADF; return -1; }
    if ((!input && !output) || !size || *size < sizeof(struct timeval)) {
        errno = EINVAL;
        return -1;
    }
    uint64_t *ms = &sockets[slot].timeout_ms[name == SO_SNDTIMEO];
    struct timeval tv;
    if (input) {
        memcpy(&tv, input, sizeof tv);
        if (tv.tv_sec < 0 || (uint64_t)tv.tv_sec > (UINT64_MAX - 1000) / 1000
            || tv.tv_usec < 0 || tv.tv_usec >= 1000000) {
            errno = EINVAL;
            return -1;
        }
        *ms = (uint64_t)tv.tv_sec * 1000 + (tv.tv_usec + 999) / 1000;
    } else {
        tv.tv_sec = *ms / 1000;
        tv.tv_usec = (*ms % 1000) * 1000;
        memcpy(output, &tv, sizeof tv);
        *size = sizeof tv;
    }
    return 0;
}

static int fd_for_slot(int slot)
{
    return (int)ORB_POSIX_SOCKET_FD_BASE + slot;
}

static uint16_t ephemeral_port(void)
{
    const uint16_t port = next_ephemeral++;
    if (next_ephemeral < 49152) next_ephemeral = 49152;
    return port;
}

static int parse_sockaddr(const struct sockaddr *addr, socklen_t length,
                          uint32_t *address, uint16_t *port)
{
    if (addr == NULL || length < sizeof(struct sockaddr_in)
        || addr->sa_family != AF_INET) {
        errno = EINVAL;
        return -1;
    }
    const struct sockaddr_in *in = (const struct sockaddr_in *)addr;
    const unsigned char *bytes = (const unsigned char *)&in->sin_addr.s_addr;
    *address = ((uint32_t)bytes[0] << 24) | ((uint32_t)bytes[1] << 16)
        | ((uint32_t)bytes[2] << 8) | bytes[3];
    *port = ntohs(in->sin_port);
    return 0;
}

static int fill_sockaddr(uint32_t address, uint16_t port,
                         struct sockaddr *addr, socklen_t *length)
{
    if (addr == NULL) return 0;
    if (length == NULL || *length < sizeof(struct sockaddr_in)) {
        errno = EINVAL;
        return -1;
    }
    struct sockaddr_in *in = (struct sockaddr_in *)addr;
    memset(in, 0, sizeof *in);
    in->sin_family = AF_INET;
    in->sin_port = htons(port);
    in->sin_addr.s_addr = htonl(address);
    *length = sizeof *in;
    return 0;
}

static void raw6_endpoint(const unsigned char raw[6], uint32_t *address,
                          uint16_t *port)
{
    *address = ((uint32_t)raw[0] << 24) | ((uint32_t)raw[1] << 16)
        | ((uint32_t)raw[2] << 8) | raw[3];
    *port = (uint16_t)(((uint16_t)raw[4] << 8) | raw[5]);
}

int orb_socket_fd_info(uint64_t fd, uint64_t *token, int *udp)
{
    const int slot = logical_slot((int)fd);
    if (slot >= 0) {
        if (!sockets[slot].used) return 3;
        *udp = sockets[slot].type == SOCK_DGRAM;
        *token = sockets[slot].token;
        return sockets[slot].token != 0 ? 1 : 2;
    }
    if (fd >= ORB_SOCKET_FD_BASE && fd <= 0xffffffffu) {
        *token = fd;
        *udp = (fd & ORB_SOCKET_FD_UDP) != 0;
        return 1;
    }
    return 0;
}

int orb_posix_socket_close_fd(int descriptor)
{
    const int slot = logical_slot(descriptor);
    if (slot >= 0) {
        if (!sockets[slot].used) return -ORB_FS_BAD_DESCRIPTOR;
        const uint64_t token = sockets[slot].token;
        const struct linger linger = sockets[slot].linger;
        const int connected = sockets[slot].peer_set && sockets[slot].type == SOCK_STREAM;
        memset(&sockets[slot], 0, sizeof sockets[slot]);
        if (token && connected && linger.l_onoff) {
            if (!linger.l_linger) return (int)orb_socket_control(token, ORB_TCP_ABORT, 0);
            const uint64_t end = orb_std_millis() + (uint64_t)linger.l_linger * 1000;
            int rc = orb_socket_close_fd(token);
            if (rc) return rc;
            while (orb_socket_control(token, ORB_TCP_PENDING, 0) > 0) {
                if (orb_std_millis() >= end) return (int)orb_socket_control(token, ORB_TCP_ABORT, 0);
                int64_t status = orb_park_network(end);
                if (status < 0) return (int)status;
            }
            return 0;
        }
        if (token != 0) return orb_socket_close_fd(token);
        return 0;
    }
    return orb_socket_close_fd((uint64_t)descriptor);
}

int socket(int domain, int type, int protocol)
{
    if (domain == AF_INET6) {
        if (type != SOCK_STREAM && type != SOCK_DGRAM) {
            errno = EINVAL;
            return -1;
        }
        if (protocol != 0
            && !((type == SOCK_STREAM && protocol == IPPROTO_TCP)
                 || (type == SOCK_DGRAM && protocol == IPPROTO_UDP))) {
            errno = EPROTONOSUPPORT;
            return -1;
        }
        return orb_socket6_create(type);
    }
    if (domain != AF_INET || (type != SOCK_STREAM && type != SOCK_DGRAM)) {
        errno = EINVAL;
        return -1;
    }
    if (protocol != 0
        && !((type == SOCK_STREAM && protocol == IPPROTO_TCP)
             || (type == SOCK_DGRAM && protocol == IPPROTO_UDP))) {
        errno = EPROTONOSUPPORT;
        return -1;
    }
    for (int slot = 0; slot < ORB_POSIX_SOCKET_SLOTS; ++slot) {
        if (!sockets[slot].used) {
            memset(&sockets[slot], 0, sizeof sockets[slot]);
            sockets[slot].used = 1;
            sockets[slot].type = type;
            sockets[slot].keep = (struct keepalive_settings){0, 7200, 75, 9};
            return fd_for_slot(slot);
        }
    }
    errno = EMFILE;
    return -1;
}

static int apply_keepalive(uint64_t token, const struct keepalive_settings *k)
{
    if (orb_socket_keepalive(token, k->enabled ? k->idle : 0, k->interval, k->count) < 0) {
        errno = EINVAL;
        return -1;
    }
    return 0;
}

static int keepalive_option(int fd, int name, const void *input, void *output, socklen_t *size)
{
    const int slot = logical_slot(fd);
    if (slot < 0 || !sockets[slot].used) { errno = EBADF; return -1; }
    if (sockets[slot].type != SOCK_STREAM) { errno = ENOPROTOOPT; return -1; }
    if ((!input && !output) || !size || *size < sizeof(int)) { errno = EINVAL; return -1; }
    struct keepalive_settings k = sockets[slot].keep;
    int *setting;
    switch (name) {
        case SO_KEEPALIVE: setting = &k.enabled; break;
        case TCP_KEEPIDLE: setting = &k.idle; break;
        case TCP_KEEPINTVL: setting = &k.interval; break;
        case TCP_KEEPCNT: setting = &k.count; break;
        default: errno = ENOPROTOOPT; return -1;
    }
    if (input) {
        memcpy(setting, input, sizeof *setting);
        if (name == SO_KEEPALIVE) k.enabled = k.enabled != 0;
        else if (*setting < 1 || *setting > (name == TCP_KEEPCNT ? 127 : 32767)) {
            errno = EINVAL;
            return -1;
        }
        if (sockets[slot].token && apply_keepalive(sockets[slot].token, &k)) return -1;
        sockets[slot].keep = k;
    } else {
        memcpy(output, setting, sizeof *setting);
        *size = sizeof *setting;
    }
    return 0;
}

static int attach_endpoint(int slot, uint64_t token)
{
    if ((sockets[slot].nodelay && orb_socket_control(token, ORB_TCP_NODELAY, 1) < 0)
        || (sockets[slot].rcvbuf && orb_socket_control(token, ORB_TCP_RCVBUF, sockets[slot].rcvbuf) < 0)) {
        (void)orb_socket_close_fd(token);
        errno = EINVAL;
        return -1;
    }
    if (sockets[slot].keep.enabled && apply_keepalive(token, &sockets[slot].keep)) {
        (void)orb_socket_close_fd(token);
        return -1;
    }
    if (sockets[slot].sndbuf && orb_socket_sndbuf(token, sockets[slot].sndbuf) < 0) {
        (void)orb_socket_close_fd(token);
        errno = EINVAL;
        return -1;
    }
    if (sockets[slot].ttl && orb_socket_ttl(token, sockets[slot].ttl) < 0) {
        (void)orb_socket_close_fd(token);
        errno = EINVAL;
        return -1;
    }
    if (sockets[slot].oobinline) {
        int64_t status = orb_socket_set_inline(token, 1);
        if (status < 0) {
            (void)orb_socket_close_fd(token);
            errno = status_errno(status);
            return -1;
        }
    }
    sockets[slot].token = token;
    return 0;
}

int bind(int sockfd, const struct sockaddr *addr, socklen_t addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_bind(sockfd, addr, addrlen);
    const int slot = logical_slot(sockfd);
    if (slot < 0 || !sockets[slot].used) {
        errno = EBADF;
        return -1;
    }
    uint32_t address;
    uint16_t port;
    if (parse_sockaddr(addr, addrlen, &address, &port) != 0) return -1;
    if (sockets[slot].bound || sockets[slot].token != 0) {
        errno = EINVAL;
        return -1;
    }
    if (port == 0) port = ephemeral_port();
    if (sockets[slot].type == SOCK_DGRAM) {
        const int64_t token = orb_socket_udp_bind(address, port);
        if (token <= 0) {
            errno = status_errno(token);
            return -1;
        }
        if (attach_endpoint(slot, (uint64_t)token) != 0) return -1;
    }
    sockets[slot].bound = 1;
    sockets[slot].address = address;
    sockets[slot].port = port;
    return 0;
}

int listen(int sockfd, int backlog)
{
    (void)backlog;
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_listen(sockfd, backlog);
    const int slot = logical_slot(sockfd);
    if (slot < 0 || !sockets[slot].used || sockets[slot].type != SOCK_STREAM) {
        errno = EINVAL;
        return -1;
    }
    if (sockets[slot].token != 0) {
        errno = EINVAL;
        return -1;
    }
    if (!sockets[slot].bound) {
        sockets[slot].address = INADDR_ANY;
        sockets[slot].port = ephemeral_port();
        sockets[slot].bound = 1;
    }
    const int64_t token = orb_socket_listen(sockets[slot].address,
                                            sockets[slot].port);
    if (token <= 0) {
        errno = status_errno(token);
        return -1;
    }
    if (attach_endpoint(slot, (uint64_t)token) != 0) return -1;
    sockets[slot].listening = 1;
    return 0;
}

int64_t orb_posix_tcp_prepare(int fd, int dontwait)
{
    const int slot = logical_slot(fd);
    if (slot < 0) return 0;
    struct posix_socket *s = &sockets[slot];
    if (s->listening) return -ORB_FS_NOT_FOUND;
    if (!s->connecting) return 0;
    const int64_t ready = orb_socket_poll(s->token);
    if (ready < 0) return ready;
    if (!(ready & 2)) {
        const int64_t status = socket_wait(fd, s->token, 2, dontwait, orb_socket_deadline(fd, 1));
        if (status < 0) return status;
    }
    s->connecting = 0;
    return 0;
}

int connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_connect(sockfd, addr, addrlen);
    const int slot = logical_slot(sockfd);
    if (slot < 0 || !sockets[slot].used) {
        errno = EBADF;
        return -1;
    }
    uint32_t address;
    uint16_t port;
    if (parse_sockaddr(addr, addrlen, &address, &port) != 0) return -1;
    if (sockets[slot].connecting) {
        const int64_t status = orb_posix_tcp_prepare(sockfd, 1);
        if (status != 0) {
            errno = status == -ORB_FS_BUSY ? EALREADY : ECONNREFUSED;
            return -1;
        }
    }
    if (sockets[slot].peer_set) {
        errno = EISCONN;
        return -1;
    }
    if (sockets[slot].type == SOCK_STREAM) {
        if (sockets[slot].token != 0) {
            errno = EISCONN;
            return -1;
        }
        const int64_t token = orb_socket_connect_ttl(address, port, sockets[slot].ttl);
        if (token <= 0) {
            errno = status_errno(token);
            return -1;
        }
        if (attach_endpoint(slot, (uint64_t)token) != 0) return -1;
    } else {
        if (sockets[slot].token == 0) {
            const uint16_t local_port = ephemeral_port();
            int64_t token = orb_socket_udp_bind(address, local_port);
            if (token <= 0) {
                sockets[slot].address = INADDR_ANY;
                token = orb_socket_udp_bind(INADDR_ANY, local_port);
            } else {
                sockets[slot].address = address;
            }
            if (token <= 0) {
                errno = status_errno(token);
                return -1;
            }
            if (attach_endpoint(slot, (uint64_t)token) != 0) return -1;
            sockets[slot].bound = 1;
            sockets[slot].port = local_port;
        }
        if (orb_socket_udp_connect(sockets[slot].token, address, port) != 0) {
            errno = ENOTCONN;
            return -1;
        }
    }
    sockets[slot].peer_set = 1;
    sockets[slot].peer_address = address;
    sockets[slot].peer_port = port;
    if (sockets[slot].type == SOCK_STREAM) {
        const uint64_t token = sockets[slot].token;
        sockets[slot].connecting = 1;
        const int64_t status = orb_posix_tcp_prepare(sockfd, 0);
        if (status == -ORB_FS_BUSY) {
            errno = EINPROGRESS;
            return -1;
        }
        if (status < 0) {
            sockets[slot].connecting = 0;
            (void)orb_socket_close_fd(token);
            sockets[slot].token = 0;
            sockets[slot].peer_set = 0;
            errno = status == -ORB_SOCKET_TIMEOUT ? ETIMEDOUT : ECONNREFUSED;
            return -1;
        }
    }
    return 0;
}

int accept(int sockfd, struct sockaddr *addr, socklen_t *addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_accept(sockfd, addr, addrlen);
    const int slot = logical_slot(sockfd);
    if (slot < 0 || !sockets[slot].used || sockets[slot].type != SOCK_STREAM
        || !sockets[slot].listening) {
        errno = EINVAL;
        return -1;
    }
    const uint64_t listener = sockets[slot].token;
    const uint64_t deadline = orb_socket_deadline(sockfd, 0);
    int64_t child;
    while ((child = orb_socket_accept(listener)) == 0) {
        child = socket_wait(sockfd, listener, 1, 0, deadline);
        if (child < 0) break;
    }
    if (child < 0) {
        errno = status_errno(child);
        return -1;
    }
    int child_slot = -1;
    for (int i = 0; i < ORB_POSIX_SOCKET_SLOTS; ++i) {
        if (!sockets[i].used) {
            child_slot = i;
            break;
        }
    }
    if (child_slot < 0) {
        (void)orb_socket_close_fd((uint64_t)child);
        errno = EMFILE;
        return -1;
    }
    memset(&sockets[child_slot], 0, sizeof sockets[child_slot]);
    sockets[child_slot].used = 1;
    sockets[child_slot].type = SOCK_STREAM;
    sockets[child_slot].linger = sockets[slot].linger;
    sockets[child_slot].nodelay = sockets[slot].nodelay;
    sockets[child_slot].rcvbuf = sockets[slot].rcvbuf;
    sockets[child_slot].keep = sockets[slot].keep;
    for (int i = 0; i < 2; ++i)
        sockets[child_slot].timeout_ms[i] = sockets[slot].timeout_ms[i];
    sockets[child_slot].sndbuf = sockets[slot].sndbuf;
    sockets[child_slot].oobinline = sockets[slot].oobinline;
    sockets[child_slot].token = (uint64_t)child;

    unsigned char raw[6];
    if (orb_socket_peer((uint64_t)child, raw, sizeof raw) == 6) {
        raw6_endpoint(raw, &sockets[child_slot].peer_address,
                      &sockets[child_slot].peer_port);
        sockets[child_slot].peer_set = 1;
    }
    if (addr != NULL) {
        const uint32_t peer_address = sockets[child_slot].peer_set
            ? sockets[child_slot].peer_address : INADDR_ANY;
        const uint16_t peer_port = sockets[child_slot].peer_set
            ? sockets[child_slot].peer_port : 0;
        if (fill_sockaddr(peer_address, peer_port, addr, addrlen) != 0) {
            (void)orb_posix_socket_close_fd(fd_for_slot(child_slot));
            return -1;
        }
    }
    return fd_for_slot(child_slot);
}

int getsockname(int sockfd, struct sockaddr *addr, socklen_t *addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_getsockname(sockfd, addr, addrlen);
    const int slot = logical_slot(sockfd);
    uint32_t address = INADDR_ANY;
    uint16_t port = 0;
    if (slot >= 0) {
        if (!sockets[slot].used) {
            errno = EBADF;
            return -1;
        }
        if (sockets[slot].bound) {
            address = sockets[slot].address;
            port = sockets[slot].port;
        } else if (sockets[slot].token != 0) {
            unsigned char raw[6];
            if (orb_socket_local(sockets[slot].token, raw, sizeof raw) == 6)
                raw6_endpoint(raw, &address, &port);
        }
    } else {
        unsigned char raw[6];
        if (orb_socket_local((uint64_t)sockfd, raw, sizeof raw) != 6) {
            errno = EBADF;
            return -1;
        }
        raw6_endpoint(raw, &address, &port);
    }
    return fill_sockaddr(address, port, addr, addrlen);
}

int getpeername(int sockfd, struct sockaddr *addr, socklen_t *addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_getpeername(sockfd, addr, addrlen);
    const int slot = logical_slot(sockfd);
    uint32_t address = 0;
    uint16_t port = 0;
    if (slot >= 0) {
        if (!sockets[slot].used) {
            errno = EBADF;
            return -1;
        }
        if (!sockets[slot].peer_set
            || (sockets[slot].connecting && orb_posix_tcp_prepare(sockfd, 1) != 0)) {
            errno = ENOTCONN;
            return -1;
        }
        address = sockets[slot].peer_address;
        port = sockets[slot].peer_port;
    } else {
        unsigned char raw[6];
        if (orb_socket_peer((uint64_t)sockfd, raw, sizeof raw) != 6) {
            errno = EBADF;
            return -1;
        }
        raw6_endpoint(raw, &address, &port);
    }
    return fill_sockaddr(address, port, addr, addrlen);
}

int shutdown(int sockfd, int how)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_shutdown(sockfd, how);
    const int slot = logical_slot(sockfd);
    uint64_t token;
    int udp;
    if (slot >= 0) {
        if (!sockets[slot].used) {
            errno = EBADF;
            return -1;
        }
        token = sockets[slot].token;
        udp = sockets[slot].type == SOCK_DGRAM;
    } else {
        if (orb_socket_fd_info((uint64_t)sockfd, &token, &udp) != 1) {
            errno = EBADF;
            return -1;
        }
    }
    if (token == 0) {
        errno = ENOTCONN;
        return -1;
    }
    if (how != SHUT_RD && how != SHUT_WR && how != SHUT_RDWR) {
        errno = EINVAL;
        return -1;
    }
    if (udp) return 0;
    const uint32_t directions = how == SHUT_RD ? 1 : (how == SHUT_WR ? 2 : 3);
    const int64_t result = orb_socket_shutdown(token, directions);
    if (result == 0) return 0;
    errno = status_errno(result);
    return -1;
}

static int is_stream_option(int level, int name)
{
    return (level == SOL_SOCKET && (name == SO_RCVBUF || name == SO_LINGER))
        || (level == IPPROTO_TCP && name == TCP_NODELAY);
}

static int stream_option(int fd, int name, const void *in, void *out, socklen_t *size)
{
    int slot = logical_slot(fd);
    if (slot < 0 || !sockets[slot].used) { errno = EBADF; return -1; }
    struct posix_socket *s = &sockets[slot];
    if (s->type != SOCK_STREAM) { errno = ENOPROTOOPT; return -1; }
    socklen_t needed = name == SO_LINGER ? sizeof(struct linger) : sizeof(int);
    if ((!in && !out) || !size || *size < needed) { errno = EINVAL; return -1; }
    if (name == SO_LINGER) {
        if (in) {
            struct linger value;
            memcpy(&value, in, sizeof value);
            if (value.l_linger < 0) { errno = EINVAL; return -1; }
            value.l_onoff = !!value.l_onoff;
            s->linger = value;
        } else memcpy(out, &s->linger, needed);
    } else if (in) {
        int value;
        memcpy(&value, in, sizeof value);
        if (name == TCP_NODELAY) value = !!value;
        else if (value <= 0 || value > 65535) { errno = EINVAL; return -1; }
        uint32_t op = name == TCP_NODELAY ? ORB_TCP_NODELAY : ORB_TCP_RCVBUF;
        if (s->token && orb_socket_control(s->token, op, value) < 0) {
            errno = EINVAL;
            return -1;
        }
        if (name == TCP_NODELAY) s->nodelay = value;
        else s->rcvbuf = value;
    } else {
        int value = name == TCP_NODELAY ? s->nodelay : (s->rcvbuf ? s->rcvbuf : 8192);
        memcpy(out, &value, needed);
    }
    *size = needed;
    return 0;
}

int setsockopt(int sockfd, int level, int optname, const void *optval,
               socklen_t optlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_setsockopt(sockfd, level, optname, optval, optlen);
    if (is_stream_option(level, optname))
        return stream_option(sockfd, optname, optval, NULL, &optlen);
    if ((level == SOL_SOCKET && optname == SO_KEEPALIVE)
        || (level == IPPROTO_TCP && optname >= TCP_KEEPIDLE && optname <= TCP_KEEPCNT))
        return keepalive_option(sockfd, optname, optval, NULL, &optlen);
    if (level == IPPROTO_IP && optname == IP_TTL) {
        const int slot = logical_slot(sockfd);
        if (slot < 0 || !sockets[slot].used) { errno = EBADF; return -1; }
        if (!optval || optlen < sizeof(int)) { errno = EINVAL; return -1; }
        int ttl;
        memcpy(&ttl, optval, sizeof ttl);
        if (ttl < 1 || ttl > 255) { errno = EINVAL; return -1; }
        if (sockets[slot].token && orb_socket_ttl(sockets[slot].token, ttl) < 0) {
            errno = EINVAL;
            return -1;
        }
        sockets[slot].ttl = ttl;
        return 0;
    }
    if (level == SOL_SOCKET && (optname == SO_RCVTIMEO || optname == SO_SNDTIMEO))
        return timeout_option(sockfd, optname, optval, NULL, &optlen);
    if (level != SOL_SOCKET || (optname != SO_REUSEADDR && optname != SO_SNDBUF && optname != SO_OOBINLINE)) {
        errno = ENOPROTOOPT;
        return -1;
    }
    if (optval == NULL || optlen < sizeof(int)) {
        errno = EINVAL;
        return -1;
    }
    int value;
    memcpy(&value, optval, sizeof value);
    const int slot = logical_slot(sockfd);
    if (slot >= 0) {
        if (!sockets[slot].used) {
            errno = EBADF;
            return -1;
        }
        if (optname == SO_SNDBUF) {
            if (sockets[slot].type != SOCK_STREAM) { errno = ENOPROTOOPT; return -1; }
            if (value <= 0 || value > 65535) { errno = EINVAL; return -1; }
            if (sockets[slot].token && orb_socket_sndbuf(sockets[slot].token, value) < 0) {
                errno = EINVAL;
                return -1;
            }
            sockets[slot].sndbuf = value;
        } else if (optname == SO_OOBINLINE) {
            if (sockets[slot].type != SOCK_STREAM) { errno = ENOPROTOOPT; return -1; }
            if (sockets[slot].token) {
                int64_t status = orb_socket_set_inline(sockets[slot].token, value != 0);
                if (status < 0) { errno = status_errno(status); return -1; }
            }
            sockets[slot].oobinline = value != 0;
        } else sockets[slot].reuseaddr = value != 0;
        return 0;
    }
    uint64_t token = 0;
    int udp = 0;
    const int kind = orb_socket_fd_info((uint64_t)sockfd, &token, &udp);
    if (kind == 0) {
        errno = ENOTSOCK;
        return -1;
    }
    if (kind == 3) {
        errno = EBADF;
        return -1;
    }
    errno = ENOPROTOOPT;
    return -1;
}

int getsockopt(int sockfd, int level, int optname, void *optval,
               socklen_t *optlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_getsockopt(sockfd, level, optname, optval, optlen);
    if (is_stream_option(level, optname))
        return stream_option(sockfd, optname, NULL, optval, optlen);
    if ((level == SOL_SOCKET && optname == SO_KEEPALIVE)
        || (level == IPPROTO_TCP && optname >= TCP_KEEPIDLE && optname <= TCP_KEEPCNT))
        return keepalive_option(sockfd, optname, NULL, optval, optlen);
    if (level == IPPROTO_IP && optname == IP_TTL) {
        const int slot = logical_slot(sockfd);
        if (slot < 0 || !sockets[slot].used) { errno = EBADF; return -1; }
        if (!optval || !optlen || *optlen < sizeof(int)) { errno = EINVAL; return -1; }
        int ttl = sockets[slot].token ? (int)orb_socket_ttl(sockets[slot].token, 0)
                                      : (sockets[slot].ttl ? sockets[slot].ttl : 64);
        if (ttl <= 0) { errno = EINVAL; return -1; }
        memcpy(optval, &ttl, sizeof ttl);
        *optlen = sizeof ttl;
        return 0;
    }
    if (level == SOL_SOCKET && (optname == SO_RCVTIMEO || optname == SO_SNDTIMEO))
        return timeout_option(sockfd, optname, NULL, optval, optlen);
    if (level != SOL_SOCKET
        || (optname != SO_REUSEADDR && optname != SO_ERROR
            && optname != SO_SNDBUF && optname != SO_TYPE && optname != SO_ACCEPTCONN
            && optname != SO_DOMAIN && optname != SO_PROTOCOL && optname != SO_OOBINLINE)) {
        errno = ENOPROTOOPT;
        return -1;
    }
    if (optval == NULL || optlen == NULL || *optlen < sizeof(int)) {
        errno = EINVAL;
        return -1;
    }
    int value = 0;
    const int slot = logical_slot(sockfd);
    if (slot >= 0) {
        if (!sockets[slot].used) {
            errno = EBADF;
            return -1;
        }
        if (optname == SO_SNDBUF) {
            if (sockets[slot].type != SOCK_STREAM) { errno = ENOPROTOOPT; return -1; }
            value = sockets[slot].sndbuf ? sockets[slot].sndbuf : 65535;
        }
        if (optname == SO_TYPE) value = sockets[slot].type;
        if (optname == SO_DOMAIN) value = AF_INET;
        if (optname == SO_ACCEPTCONN) value = sockets[slot].listening;
        if (optname == SO_PROTOCOL) value = sockets[slot].type == SOCK_STREAM ? IPPROTO_TCP : IPPROTO_UDP;
        if (optname == SO_OOBINLINE) {
            if (sockets[slot].type != SOCK_STREAM) { errno = ENOPROTOOPT; return -1; }
            value = sockets[slot].oobinline;
        }
        if (optname == SO_REUSEADDR) value = sockets[slot].reuseaddr;
        if (optname == SO_ERROR && sockets[slot].connecting) {
            const int64_t ready = orb_socket_poll(sockets[slot].token);
            if (ready < 0) {
                sockets[slot].connecting = 0;
                sockets[slot].peer_set = 0;
                (void)orb_socket_close_fd(sockets[slot].token);
                sockets[slot].token = 0;
                value = ready == -ORB_SOCKET_TIMEOUT ? ETIMEDOUT : ECONNREFUSED;
            } else if (ready & 2) {
                sockets[slot].connecting = 0;
            }
        }
    } else {
        uint64_t token = 0;
        int udp = 0;
        const int kind = orb_socket_fd_info((uint64_t)sockfd, &token, &udp);
        if (kind == 0) {
            errno = ENOTSOCK;
            return -1;
        }
        if (kind == 3) {
            errno = EBADF;
            return -1;
        }
        if (optname == SO_TYPE) value = udp ? SOCK_DGRAM : SOCK_STREAM;
        else if (optname == SO_DOMAIN) value = AF_INET;
        else if (optname == SO_PROTOCOL) value = udp ? IPPROTO_UDP : IPPROTO_TCP;
        else if (optname != SO_ERROR) { errno = ENOPROTOOPT; return -1; }
    }
    memcpy(optval, &value, sizeof value);
    *optlen = sizeof(int);
    return 0;
}

static void endpoint_raw6(uint32_t address, uint16_t port, unsigned char raw[6])
{
    raw[0] = (unsigned char)(address >> 24);
    raw[1] = (unsigned char)(address >> 16);
    raw[2] = (unsigned char)(address >> 8);
    raw[3] = (unsigned char)address;
    raw[4] = (unsigned char)(port >> 8);
    raw[5] = (unsigned char)port;
}

ssize_t sendto(int sockfd, const void *buf, size_t len, int flags,
               const struct sockaddr *dest_addr, socklen_t addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_sendto(sockfd, buf, len, flags, dest_addr, addrlen);
    if (buf == NULL && len != 0) {
        errno = EINVAL;
        return -1;
    }
    if ((flags & ~(MSG_OOB | MSG_DONTWAIT | MSG_NOSIGNAL)) != 0) {
        errno = EINVAL;
        return -1;
    }
    uint64_t token = 0;
    int udp = 0;
    const int kind = orb_socket_fd_info((uint64_t)sockfd, &token, &udp);
    if (kind == 0) {
        errno = ENOTSOCK;
        return -1;
    }
    if (kind != 1) {
        errno = kind == 2 ? ENOTCONN : EBADF;
        return -1;
    }
    if (udp && (flags & MSG_OOB)) { errno = ENOTSUP; return -1; }
    if (udp) {
        if (len > 1472) {
            errno = EMSGSIZE;
            return -1;
        }
        unsigned char raw[6];
        const void *destination = NULL;
        if (dest_addr != NULL) {
            uint32_t address;
            uint16_t port;
            if (parse_sockaddr(dest_addr, addrlen, &address, &port) != 0)
                return -1;
            endpoint_raw6(address, port, raw);
            destination = raw;
        }
        const int64_t result = orb_socket_udp_send(token, buf, len, destination);
        if (result >= 0) return (ssize_t)result;
        errno = (destination == NULL && result == -ORB_FS_BAD_DESCRIPTOR)
            ? EDESTADDRREQ : status_errno(result);
        return -1;
    }
    if (dest_addr != NULL) {
        errno = EISCONN;
        return -1;
    }
    if (len == 0) return 0;
    int64_t result;
    if (flags & MSG_OOB) {
        if (len > 512) { errno = EMSGSIZE; return -1; }
        result = orb_posix_tcp_prepare(sockfd, flags & MSG_DONTWAIT);
        const uint64_t deadline = orb_socket_deadline(sockfd, 1);
        while (!result) {
            result = orb_socket_send_urgent(token, buf, len);
            if (result != -ORB_FS_BUSY) break;
            result = socket_wait(sockfd, token, 2, flags & MSG_DONTWAIT, deadline);
        }
    } else result = socket_tcp_write(sockfd, token, buf, len, flags & MSG_DONTWAIT);
    if (result > 0) return (ssize_t)result;
    if (result == 0) {
        errno = EIO;
        return -1;
    }
    errno = status_errno(result);
    return -1;
}

ssize_t send(int sockfd, const void *buf, size_t len, int flags)
{
    return sendto(sockfd, buf, len, flags, NULL, 0);
}

ssize_t recvfrom(int sockfd, void *buf, size_t len, int flags,
                 struct sockaddr *src_addr, socklen_t *addrlen)
{
    if (orb_socket6_is_fd(sockfd))
        return orb_socket6_recvfrom(sockfd, buf, len, flags, src_addr, addrlen);
    if (buf == NULL && len != 0) {
        errno = EINVAL;
        return -1;
    }
    if (src_addr != NULL && addrlen == NULL) {
        errno = EINVAL;
        return -1;
    }
    if ((flags & ~(MSG_OOB | MSG_PEEK | MSG_DONTWAIT | MSG_NOSIGNAL | MSG_WAITALL)) != 0) {
        errno = EINVAL;
        return -1;
    }
    const uint64_t deadline = orb_socket_deadline(sockfd, 0);
    const int peek = (flags & MSG_PEEK) != 0;
    uint64_t token = 0;
    int udp = 0;
    const int kind = orb_socket_fd_info((uint64_t)sockfd, &token, &udp);
    if (kind == 0) {
        errno = ENOTSOCK;
        return -1;
    }
    if (kind != 1) {
        errno = kind == 2 ? ENOTCONN : EBADF;
        return -1;
    }
    if (udp && (flags & MSG_OOB)) { errno = ENOTSUP; return -1; }
    if (udp) {
        unsigned char raw[6];
        int64_t result;
        for (;;) {
            result = peek ? orb_socket_udp_peek(token, buf, len, raw)
                          : orb_socket_udp_recv(token, buf, len, raw);
            if (result != -1) break;
            result = socket_wait(sockfd, token, 1, flags & MSG_DONTWAIT, deadline);
            if (result != 0) break;
        }
        if (result < 0) {
            errno = status_errno(result);
            return -1;
        }
        if (src_addr != NULL) {
            uint32_t address;
            uint16_t port;
            raw6_endpoint(raw, &address, &port);
            if (fill_sockaddr(address, port, src_addr, addrlen) != 0)
                return -1;
        }
        return (ssize_t)result;
    }
    int mode = peek;
    if (flags & MSG_OOB) mode = peek ? 4 : 3;
    else if (peek && (flags & MSG_WAITALL))
        mode = ((flags & MSG_DONTWAIT) || orb_posix_nonblocking(sockfd)) ? 5 : 2;
    size_t total = 0;
    while (total < len) {
        const int64_t n = socket_tcp_read(sockfd, token, (unsigned char *)buf + total,
                                          len - total, mode, flags & MSG_DONTWAIT, deadline);
        if (n < 0 && total == 0) {
            errno = status_errno(n);
            return -1;
        }
        if (n <= 0) break;
        total += (size_t)n;
        if (mode || !(flags & MSG_WAITALL)) break;
    }
    if (src_addr != NULL) {
        unsigned char raw[6];
        if (orb_socket_peer(token, raw, sizeof raw) == 6) {
            uint32_t address;
            uint16_t port;
            raw6_endpoint(raw, &address, &port);
            if (fill_sockaddr(address, port, src_addr, addrlen) != 0)
                return -1;
        } else if (fill_sockaddr(INADDR_ANY, 0, src_addr, addrlen) != 0) {
            return -1;
        }
    }
    return (ssize_t)total;
}

ssize_t recv(int sockfd, void *buf, size_t len, int flags)
{
    return recvfrom(sockfd, buf, len, flags, NULL, NULL);
}

in_addr_t inet_addr(const char *text)
{
    struct in_addr address;
    if (!inet_aton(text, &address)) return (in_addr_t)-1;
    return address.s_addr;
}

int inet_aton(const char *text, struct in_addr *address)
{
    if (text == NULL || address == NULL) return 0;
    uint32_t parts[4];
    int count = 0;
    const char *cursor = text;
    while (count < 4) {
        uint32_t value = 0;
        int digits = 0;
        while (*cursor >= '0' && *cursor <= '9') {
            value = value * 10 + (uint32_t)(*cursor - '0');
            if (value > 255) return 0;
            ++cursor;
            ++digits;
        }
        if (digits == 0) return 0;
        parts[count++] = value;
        if (*cursor == '.') {
            if (count == 4) return 0;
            ++cursor;
        } else {
            break;
        }
    }
    if (count != 4 || *cursor != '\0') return 0;
    const uint32_t host = (parts[0] << 24) | (parts[1] << 16)
        | (parts[2] << 8) | parts[3];
    address->s_addr = htonl(host);
    return 1;
}

char *inet_ntoa(struct in_addr address)
{
    static char buffer[16];
    const uint32_t host = ntohl(address.s_addr);
    unsigned char *out = (unsigned char *)buffer;
    for (int part = 3; part >= 0; --part) {
        uint32_t value = (host >> (part * 8)) & 0xffu;
        if (value >= 100) *out++ = (unsigned char)('0' + value / 100);
        if (value >= 10) *out++ = (unsigned char)('0' + (value / 10) % 10);
        *out++ = (unsigned char)('0' + value % 10);
        if (part != 0) *out++ = '.';
    }
    *out = '\0';
    return buffer;
}

static int hex_value(char c)
{
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int parse6_groups(const char *start, const char *end,
                         uint16_t groups[8], int *count)
{
    const char *cursor = start;
    int used = 0;
    if (cursor == end) {
        *count = 0;
        return 1;
    }
    while (cursor < end) {
        uint32_t value = 0;
        int digits = 0;
        while (cursor < end && hex_value(*cursor) >= 0) {
            value = (value << 4) | (uint32_t)hex_value(*cursor);
            if (value > 0xffffu) return 0;
            ++cursor;
            ++digits;
        }
        if (digits == 0 || digits > 4) return 0;
        if (used >= 8) return 0;
        groups[used++] = (uint16_t)value;
        if (cursor == end) break;
        if (*cursor != ':') return 0;
        ++cursor;
        if (cursor == end) return 0;
    }
    *count = used;
    return 1;
}

int inet_pton(int af, const char *src, void *dst)
{
    if (src == NULL || dst == NULL) {
        errno = EINVAL;
        return 0;
    }
    if (af == AF_INET) {
        struct in_addr address;
        if (!inet_aton(src, &address)) return 0;
        memcpy(dst, &address.s_addr, 4);
        return 1;
    }
    if (af != AF_INET6) {
        errno = EAFNOSUPPORT;
        return -1;
    }
    unsigned char *out = dst;
    const char *end = src + strlen(src);
    const char *compressed = strstr(src, "::");
    uint16_t left[8];
    uint16_t right[8];
    int left_count = 0;
    int right_count = 0;
    if (compressed != NULL) {
        if (strstr(compressed + 1, "::") != NULL) return 0;
        if (!parse6_groups(src, compressed, left, &left_count)) return 0;
        if (!parse6_groups(compressed + 2, end, right, &right_count)) return 0;
        if (left_count + right_count > 7) return 0;
        int index = 0;
        for (int i = 0; i < left_count; ++i) {
            out[index * 2] = (unsigned char)(left[i] >> 8);
            out[index * 2 + 1] = (unsigned char)left[i];
            ++index;
        }
        while (index < 8 - right_count) {
            out[index * 2] = 0;
            out[index * 2 + 1] = 0;
            ++index;
        }
        for (int i = 0; i < right_count; ++i) {
            out[index * 2] = (unsigned char)(right[i] >> 8);
            out[index * 2 + 1] = (unsigned char)right[i];
            ++index;
        }
        return 1;
    }
    if (!parse6_groups(src, end, left, &left_count) || left_count != 8) return 0;
    for (int i = 0; i < 8; ++i) {
        out[i * 2] = (unsigned char)(left[i] >> 8);
        out[i * 2 + 1] = (unsigned char)left[i];
    }
    return 1;
}

const char *inet_ntop(int af, const void *src, char *dst, socklen_t size)
{
    if (src == NULL || dst == NULL) {
        errno = EINVAL;
        return NULL;
    }
    if (af == AF_INET) {
        const unsigned char *bytes = src;
        int written = snprintf(dst, size, "%u.%u.%u.%u",
                               bytes[0], bytes[1], bytes[2], bytes[3]);
        if (written < 0 || (socklen_t)written >= size) {
            errno = ENOSPC;
            return NULL;
        }
        return dst;
    }
    if (af != AF_INET6) {
        errno = EAFNOSUPPORT;
        return NULL;
    }
    const unsigned char *bytes = src;
    uint16_t groups[8];
    for (int i = 0; i < 8; ++i)
        groups[i] = (uint16_t)(((uint16_t)bytes[i * 2] << 8) | bytes[i * 2 + 1]);
    int best_start = -1;
    int best_length = 0;
    for (int i = 0; i < 8;) {
        if (groups[i] != 0) { ++i; continue; }
        int start = i;
        while (i < 8 && groups[i] == 0) ++i;
        const int length = i - start;
        if (length > best_length && length >= 2) {
            best_start = start;
            best_length = length;
        }
    }
    char buffer[64];
    size_t used = 0;
    for (int i = 0; i < 8; ++i) {
        if (i == best_start) {
            buffer[used++] = ':';
            buffer[used++] = ':';
            i += best_length - 1;
            continue;
        }
        if (used != 0 && buffer[used - 1] != ':') buffer[used++] = ':';
        static const char digits[] = "0123456789abcdef";
        char part[4];
        int count = 0;
        uint16_t value = groups[i];
        do {
            part[count++] = digits[value & 0xf];
            value >>= 4;
        } while (value != 0);
        while (count > 0) buffer[used++] = part[--count];
    }
    buffer[used] = '\0';
    if (used + 1 > size) {
        errno = ENOSPC;
        return NULL;
    }
    memcpy(dst, buffer, used + 1);
    return dst;
}
