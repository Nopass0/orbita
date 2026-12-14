/* Exercise the POSIX socket facade against a small ABI mock. */
#include <assert.h>
#undef assert
#define assert(condition) do { if (!(condition)) return __LINE__; } while (0)
#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>

#include "orbita.h"

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static uint32_t last_listen_address;
static uint16_t last_listen_port;
static uint32_t last_connect_address;
static uint16_t last_connect_port;
static uint32_t last_udp_bind_address;
static uint16_t last_udp_bind_port;
static uint32_t last_udp_connect_address;
static uint16_t last_udp_connect_port;
static uint32_t last_shutdown_directions;
static uint64_t last_closed_token;
static uint32_t last_udp_send_address;
static uint16_t last_udp_send_port;
static int udp_peer_connected;
static int udp_send_used_null;
static int udp_peek_calls;
static int64_t udp_recv_result;
static int64_t socket_poll_bits;
static int64_t socket_read_result;
static int64_t socket_send_result;
static int nonblocking;
static int accept_pending;
static int wait_yields;
int orb_posix_nonblocking(uint64_t fd) { (void)fd; return nonblocking; }
void thrd_yield(void) {
    ++wait_yields;
    socket_poll_bits = 3;
    socket_read_result = 1;
    accept_pending = 0;
}

int64_t orb_socket_listen(uint32_t address, uint16_t port) {
    last_listen_address = address;
    last_listen_port = port;
    return 0x40000000;
}
int64_t orb_socket_connect(uint32_t address, uint16_t port) {
    last_connect_address = address;
    last_connect_port = port;
    return 0x40000001;
}
int64_t orb_socket_connect_ttl(uint32_t address, uint16_t port, uint32_t ttl) {
    assert(ttl <= 255);
    return orb_socket_connect(address, port);
}
int64_t orb_socket_ttl(uint64_t token, uint32_t ttl) {
    assert(token && ttl <= 255);
    return ttl ? 0 : 64;
}
int64_t orb_socket_accept(uint64_t listener) {
    if (accept_pending) return 0;
    return listener == 0x40000000 ? 0x40000002 : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_udp_bind(uint32_t address, uint16_t port) {
    last_udp_bind_address = address;
    last_udp_bind_port = port;
    return 0x60000000;
}
int64_t orb_socket_udp_connect(uint64_t token, uint32_t address, uint16_t port) {
    (void)token;
    last_udp_connect_address = address;
    last_udp_connect_port = port;
    udp_peer_connected = 1;
    return 0;
}
int64_t orb_socket_peer(uint64_t token, void *address, size_t capacity) {
    (void)token;
    if (address == NULL || capacity < 6) return -ORB_FS_INVALID_ARGUMENT;
    static const unsigned char raw[6] = {10, 0, 2, 2, 0x30, 0x39};
    memcpy(address, raw, sizeof raw);
    return 6;
}
int64_t orb_socket_local(uint64_t token, void *address, size_t capacity) {
    (void)token;
    if (address == NULL || capacity < 6) return -ORB_FS_INVALID_ARGUMENT;
    static const unsigned char raw[6] = {127, 0, 0, 1, 0x30, 0x39};
    memcpy(address, raw, sizeof raw);
    return 6;
}
int64_t orb_socket_shutdown(uint64_t token, uint32_t directions) {
    (void)token;
    last_shutdown_directions = directions;
    return 0;
}
int orb_socket_close_fd(uint64_t token) {
    last_closed_token = token;
    return 0;
}
int64_t orb_socket_udp_send(uint64_t token, const void *data, size_t length,
                            const void *destination) {
    (void)token; (void)data;
    if (destination == NULL) {
        if (!udp_peer_connected) return -ORB_FS_BAD_DESCRIPTOR;
        udp_send_used_null = 1;
    } else {
        const unsigned char *raw = destination;
        last_udp_send_address = ((uint32_t)raw[0] << 24)
            | ((uint32_t)raw[1] << 16) | ((uint32_t)raw[2] << 8) | raw[3];
        last_udp_send_port = (uint16_t)(((uint16_t)raw[4] << 8) | raw[5]);
    }
    return (int64_t)length;
}
int64_t orb_socket_udp_recv(uint64_t token, void *data, size_t length,
                            void *source) {
    (void)token;
    if (source != NULL) {
        static const unsigned char raw[6] = {10, 0, 2, 2, 0x30, 0x39};
        memcpy(source, raw, sizeof raw);
    }
    if (data != NULL && length != 0) *(char *)data = 'U';
    return udp_recv_result;
}
int64_t orb_socket_udp_peek(uint64_t token, void *data, size_t length,
                            void *source) {
    ++udp_peek_calls;
    return orb_socket_udp_recv(token, data, length, source);
}
int64_t orb_park_network(uint64_t deadline) {
    (void)deadline; thrd_yield(); return 0;
}
int64_t orb_socket_poll(uint64_t token) {
    (void)token;
    return socket_poll_bits;
}
uint64_t orb_std_millis(void) { static uint64_t ticks; return ++ticks; }
static uint32_t read_mode;
int64_t orb_socket_send_urgent(uint64_t token, const void *data, size_t length) {
    assert(token && length == 1 && *(const char *)data == '!');
    return 1;
}
int64_t orb_socket_keepalive(uint64_t token, uint32_t idle, uint32_t interval, uint32_t count) {
    assert(token && idle <= 32767 && interval && count);
    return 0;
}
int64_t orb_socket_control(uint64_t token, uint32_t op, uint32_t value) {
    assert(token && op >= ORB_TCP_NODELAY && op <= ORB_TCP_PENDING);
    (void)value;
    return 0;
}

int64_t orb_socket_sndbuf(uint64_t token, uint32_t size) {
    assert(token && size && size <= 65535);
    return 0;
}
int64_t orb_socket_set_inline(uint64_t token, uint32_t enabled) {
    assert(token && enabled <= 1);
    return 0;
}
int64_t orb_socket_read(uint64_t token, void *data, size_t length,
                        uint32_t peek) {
    (void)token; (void)data; (void)length; read_mode = peek;
    return socket_read_result;
}
int64_t orb_socket_send(uint64_t token, const void *data, size_t length) {
    (void)token; (void)data; (void)length;
    return socket_send_result;
}

static uint64_t last6_connect_local;
static uint64_t last6_connect_peer;
int64_t orb_socket6_tcp_connect(const void *local, const void *peer, uint32_t ttl) {
    (void)ttl;
    last6_connect_local = (uint64_t)(uintptr_t)local;
    last6_connect_peer = (uint64_t)(uintptr_t)peer;
    return 42;
}
int64_t orb_socket6_tcp_listen(const void *local) {
    (void)local;
    return 42;
}
int64_t orb_socket6_local_id(uint64_t id, void *out) {
    (void)id;
    if (out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    unsigned char endpoint[18] = {0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,0xbb,0x80};
    memcpy(out, endpoint, 18);
    return 18;
}
int64_t orb_socket6_peer_id(uint64_t id, void *out) {
    (void)id;
    if (out == NULL) return -ORB_FS_INVALID_ARGUMENT;
    unsigned char endpoint[18] = {0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,0x30,0x39};
    memcpy(out, endpoint, 18);
    return 18;
}
int64_t orb_socket6_accept_id(uint64_t id) {
    return id == 42 ? 44 : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket6_shutdown_id(uint64_t id, uint32_t directions) {
    (void)id; (void)directions;
    return 0;
}
int64_t orb_socket6_send_id(uint64_t id, const void *data, size_t length) {
    (void)id; (void)data;
    return (int64_t)length;
}
int64_t orb_socket6_read_id(uint64_t id, void *data, size_t length, uint32_t peek) {
    (void)id; (void)peek;
    if (data != NULL && length != 0) *(char *)data = '6';
    return 1;
}
int64_t orb_socket6_poll_id(uint64_t id) { (void)id; return 3; }
int64_t orb_socket6_close_id(uint64_t id) { (void)id; return 0; }
int64_t orb_socket6_udp_bind(const void *local) {
    (void)local;
    return (int64_t)((UINT64_C(1) << 30) | 5);
}
int64_t orb_socket6_udp_connect(uint64_t id, const void *peer) {
    (void)id; (void)peer;
    return 0;
}
int64_t orb_socket6_sendto_id(uint64_t id, const void *data, size_t length,
                              const void *destination) {
    (void)id; (void)data; (void)destination;
    return (int64_t)length;
}
int64_t orb_socket6_recv_id(uint64_t id, void *data, size_t length,
                            void *source) {
    (void)id;
    if (source != NULL) {
        unsigned char endpoint[18] = {0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,0x30,0x39};
        memcpy(source, endpoint, 18);
    }
    if (data != NULL && length != 0) *(char *)data = 'U';
    return 1;
}
int64_t orb_socket6_peek_id(uint64_t id, void *data, size_t length,
                            void *source) {
    return orb_socket6_recv_id(id, data, length, source);
}
int64_t orb_socket6_udp_poll_id(uint64_t id) { (void)id; return 3; }
int64_t orb_socket6_udp_close_id(uint64_t id) { (void)id; return 0; }
int64_t orb_socket6_join_multicast(uint64_t id, const void *group) {
    (void)id; (void)group; return 0;
}
int64_t orb_socket6_leave_multicast(uint64_t id, const void *group) {
    (void)id; (void)group; return 0;
}

int main(void)
{
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    assert(listener >= 0);
    struct sockaddr_in address;
    memset(&address, 0, sizeof address);
    address.sin_family = AF_INET;
    address.sin_port = htons(12345);
    address.sin_addr.s_addr = inet_addr("127.0.0.1");
    assert(address.sin_addr.s_addr == htonl(0x7f000001u));
    assert(bind(listener, (const struct sockaddr *)&address, sizeof address) == 0);
    assert(listen(listener, 4) == 0);
    assert(last_listen_address == 0x7f000001u && last_listen_port == 12345);

    struct sockaddr_in local;
    socklen_t local_length = sizeof local;
    assert(getsockname(listener, (struct sockaddr *)&local, &local_length) == 0);
    assert(local.sin_family == AF_INET && ntohs(local.sin_port) == 12345);
    assert(local_length == sizeof local);
    assert(!strcmp(inet_ntoa(local.sin_addr), "127.0.0.1"));

    int reuse = 1;
    assert(setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, &reuse,
                      sizeof reuse) == 0);
    int got_reuse = 0;
    socklen_t option_length = sizeof got_reuse;
    assert(getsockopt(listener, SOL_SOCKET, SO_REUSEADDR, &got_reuse,
                      &option_length) == 0);
    assert(got_reuse == 1 && option_length == sizeof got_reuse);
    int so_error = -1;
    option_length = sizeof so_error;
    assert(getsockopt(listener, SOL_SOCKET, SO_ERROR, &so_error,
                      &option_length) == 0);
    assert(so_error == 0 && option_length == sizeof so_error);

    int client = socket(AF_INET, SOCK_STREAM, 0);
    assert(client >= 0);
    got_reuse = 1;
    option_length = sizeof got_reuse;
    assert(getsockopt(client, SOL_SOCKET, SO_REUSEADDR, &got_reuse,
                      &option_length) == 0 && got_reuse == 0);
    error_slot = 0;
    assert(setsockopt(listener, 99, SO_REUSEADDR, &reuse, sizeof reuse) == -1
           && error_slot == ENOPROTOOPT);
    error_slot = 0;
    assert(setsockopt(listener, SOL_SOCKET, SO_ERROR, &reuse, sizeof reuse) == -1
           && error_slot == ENOPROTOOPT);
    error_slot = 0;
    assert(setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, NULL, 0) == -1
           && error_slot == EINVAL);
    error_slot = 0;
    option_length = sizeof got_reuse;
    assert(getsockopt(9999, SOL_SOCKET, SO_REUSEADDR, &got_reuse,
                      &option_length) == -1 && error_slot == ENOTSOCK);
    assert(connect(client, (const struct sockaddr *)&address, sizeof address) == 0);
    assert(wait_yields == 1);
    wait_yields = 0;
    socket_poll_bits = 0;
    assert(last_connect_address == 0x7f000001u && last_connect_port == 12345);

    struct sockaddr_in peer;
    socklen_t peer_length = sizeof peer;
    char invalid_byte;
    assert(recv(listener, &invalid_byte, 1, 0) == -1 && error_slot == ENOTCONN);
    nonblocking = accept_pending = 1;
    assert(accept(listener, NULL, NULL) == -1 && error_slot == EAGAIN);
    nonblocking = 0;
    int accepted = accept(listener, (struct sockaddr *)&peer, &peer_length);
    assert(accepted >= 0 && wait_yields == 1);
    assert(peer.sin_family == AF_INET && ntohs(peer.sin_port) == 12345);
    assert(peer_length == sizeof peer);
    assert(getpeername(accepted, (struct sockaddr *)&peer, &peer_length) == 0);
    assert(ntohs(peer.sin_port) == 12345);
    struct linger bad_linger = {1, -1};
    assert(setsockopt(accepted, SOL_SOCKET, SO_LINGER, &bad_linger, sizeof bad_linger) == -1);
    assert(error_slot == EINVAL);
    int excessive = 128;
    assert(setsockopt(accepted, IPPROTO_TCP, TCP_KEEPCNT, &excessive, sizeof excessive) == -1);
    assert(error_slot == EINVAL);
    socket_send_result = 1;
    assert(send(client, "x", 1, 0) == 1);
    socket_read_result = 1;
    char tcp_byte = 0;
    assert(recv(accepted, &tcp_byte, 1, MSG_PEEK) == 1);
    assert(send(client, "!", 1, MSG_OOB) == 1);
    assert(recv(accepted, &tcp_byte, 1, MSG_OOB | MSG_PEEK) == 1 && read_mode == 4);
    assert(recv(accepted, &tcp_byte, 1, MSG_OOB) == 1 && read_mode == 3);
    char whole[3];
    assert(recv(accepted, whole, 3, MSG_PEEK | MSG_WAITALL) == 1 && read_mode == 2);
    assert(recv(accepted, whole, 3, MSG_PEEK | MSG_WAITALL | MSG_DONTWAIT) == 1 && read_mode == 5);
    assert(recv(accepted, whole, sizeof whole, MSG_WAITALL) == 3);
    socket_poll_bits = 0;
    socket_read_result = -ORB_FS_BUSY;
    assert(recv(accepted, whole, 1, MSG_DONTWAIT) == -1 && error_slot == EAGAIN);
    assert(recv(accepted, whole, 1, 0) == 1 && wait_yields == 2);
    socket_read_result = 0;
    assert(recv(accepted, whole, 3, MSG_WAITALL) == 0);

    struct timeval duration = {0, 1};
    assert(setsockopt(accepted, SOL_SOCKET, SO_RCVTIMEO, &duration, sizeof duration) == 0);
    socklen_t duration_size = sizeof duration;
    assert(getsockopt(accepted, SOL_SOCKET, SO_RCVTIMEO, &duration, &duration_size) == 0
           && duration.tv_usec == 1000);
    duration.tv_usec = 1000000;
    assert(setsockopt(accepted, SOL_SOCKET, SO_SNDTIMEO, &duration, sizeof duration) == -1);
    socket_read_result = -ORB_FS_BUSY;
    assert(recv(accepted, whole, 3, 0) == -1 && error_slot == EAGAIN);
    socket_read_result = 0;
    assert(shutdown(client, SHUT_WR) == 0 && last_shutdown_directions == 2);
    assert(orb_posix_socket_close_fd(accepted) == 0
           && last_closed_token == 0x40000002);
    assert(orb_posix_socket_close_fd(client) == 0);
    assert(orb_posix_socket_close_fd(listener) == 0);

    int pending = socket(AF_INET, SOCK_STREAM, 0);
    nonblocking = 1;
    socket_poll_bits = 0;
    assert(connect(pending, (const struct sockaddr *)&address, sizeof address) == -1
           && error_slot == EINPROGRESS);
    assert(connect(pending, (const struct sockaddr *)&address, sizeof address) == -1
           && error_slot == EALREADY);
    assert(send(pending, "x", 1, 0) == -1 && error_slot == EAGAIN);
    assert(getpeername(pending, (struct sockaddr *)&peer, &peer_length) == -1
           && error_slot == ENOTCONN);
    socket_poll_bits = -ORB_FS_BAD_DESCRIPTOR;
    option_length = sizeof so_error;
    assert(getsockopt(pending, SOL_SOCKET, SO_ERROR, &so_error, &option_length) == 0
           && so_error == ECONNREFUSED);
    assert(getsockopt(pending, SOL_SOCKET, SO_ERROR, &so_error, &option_length) == 0
           && so_error == 0);
    assert(orb_posix_socket_close_fd(pending) == 0);
    nonblocking = 0;

    int datagram = socket(AF_INET, SOCK_DGRAM, 0);
    assert(datagram >= 0);
    struct sockaddr_in udp_address;
    memset(&udp_address, 0, sizeof udp_address);
    udp_address.sin_family = AF_INET;
    udp_address.sin_port = htons(23456);
    udp_address.sin_addr.s_addr = inet_addr("127.0.0.1");
    assert(bind(datagram, (const struct sockaddr *)&udp_address,
                sizeof udp_address) == 0);
    assert(last_udp_bind_address == 0x7f000001u && last_udp_bind_port == 23456);
    assert(sendto(datagram, "s", 1, 0, (const struct sockaddr *)&udp_address,
                  sizeof udp_address) == 1);
    assert(last_udp_send_address == 0x7f000001u && last_udp_send_port == 23456);
    error_slot = 0;
    assert(sendto(datagram, "s", 1, 0, NULL, 0) == -1
           && error_slot == EDESTADDRREQ);
    assert(connect(datagram, (const struct sockaddr *)&udp_address,
                   sizeof udp_address) == 0);
    assert(last_udp_connect_address == 0x7f000001u
           && last_udp_connect_port == 23456);
    assert(sendto(datagram, "s", 1, 0, NULL, 0) == 1 && udp_send_used_null);

    socket_poll_bits = 3;
    udp_recv_result = 1;
    struct sockaddr_in source;
    socklen_t source_length = sizeof source;
    char udp_byte = 0;
    assert(recvfrom(datagram, &udp_byte, 1, 0, (struct sockaddr *)&source,
                    &source_length) == 1 && udp_byte == 'U');
    assert(source.sin_family == AF_INET && ntohs(source.sin_port) == 12345);
    assert(!strcmp(inet_ntoa(source.sin_addr), "10.0.2.2"));
    assert(udp_peek_calls == 0);
    source_length = sizeof source;
    assert(recvfrom(datagram, &udp_byte, 1, MSG_PEEK, (struct sockaddr *)&source,
                    &source_length) == 1 && udp_peek_calls == 1);
    socket_poll_bits = 2;
    udp_recv_result = -1;
    nonblocking = 1;
    error_slot = 0;
    assert(recvfrom(datagram, &udp_byte, 1, 0, NULL, NULL) == -1
           && error_slot == EAGAIN);
    char large[1473] = {0};
    error_slot = 0;
    assert(sendto(datagram, large, sizeof large, 0, NULL, 0) == -1
           && error_slot == EMSGSIZE);
    error_slot = 0;
    assert(sendto(9999, "x", 1, 0, NULL, 0) == -1 && error_slot == ENOTSOCK);
    assert(orb_posix_socket_close_fd(datagram) == 0);

    error_slot = 0;
    assert(socket(AF_INET, 99, 0) == -1 && error_slot == EINVAL);
    error_slot = 0;
    assert(socket(AF_INET, SOCK_STREAM, 99) == -1
           && error_slot == EPROTONOSUPPORT);
    error_slot = 0;
    assert(bind(9999, (const struct sockaddr *)&address, sizeof address) == -1
           && error_slot == EBADF);
    error_slot = 0;
    assert(socket(AF_UNSPEC, SOCK_STREAM, 0) == -1 && error_slot == EINVAL);

    struct in6_addr loop6 = IN6ADDR_LOOPBACK_INIT;
    struct sockaddr_in6 address6;
    memset(&address6, 0, sizeof address6);
    address6.sin6_family = AF_INET6;
    address6.sin6_port = htons(48004);
    address6.sin6_addr = loop6;
    int listener6 = socket(AF_INET6, SOCK_STREAM, 0);
    assert(listener6 >= 0);
    assert(bind(listener6, (const struct sockaddr *)&address6,
                sizeof address6) == 0);
    assert(listen(listener6, 4) == 0);
    struct sockaddr_in6 local6;
    socklen_t local6_length = sizeof local6;
    assert(getsockname(listener6, (struct sockaddr *)&local6,
                       &local6_length) == 0);
    assert(local6.sin6_family == AF_INET6 && ntohs(local6.sin6_port) == 48004);
    int client6 = socket(AF_INET6, SOCK_STREAM, 0);
    assert(client6 >= 0);
    assert(connect(client6, (const struct sockaddr *)&address6,
                   sizeof address6) == 0);
    assert(last6_connect_local != 0 && last6_connect_peer != 0);
    struct sockaddr_in6 peer6;
    socklen_t peer6_length = sizeof peer6;
    int accepted6 = accept(listener6, (struct sockaddr *)&peer6,
                           &peer6_length);
    assert(accepted6 >= 0 && ntohs(peer6.sin6_port) == 12345);
    peer6_length = sizeof peer6;
    assert(getpeername(accepted6, (struct sockaddr *)&peer6,
                       &peer6_length) == 0);
    assert(ntohs(peer6.sin6_port) == 12345);
    assert(shutdown(client6, SHUT_WR) == 0);
    assert(send(accepted6, "x", 1, 0) == 1);
    char byte6 = 0;
    assert(recv(accepted6, &byte6, 1, 0) == 1 && byte6 == '6');
    assert(orb_socket6_close(accepted6) == 0);
    assert(orb_socket6_close(client6) == 0);
    assert(orb_socket6_close(listener6) == 0);
    unsigned char address_bytes[16] = {0};
    assert(inet_pton(AF_INET, "127.0.0.1", address_bytes) == 1
           && address_bytes[0] == 127 && address_bytes[3] == 1);
    char text[64];
    assert(inet_ntop(AF_INET, address_bytes, text, sizeof text) != NULL
           && !strcmp(text, "127.0.0.1"));
    assert(inet_pton(AF_INET6, "::1", address_bytes) == 1
           && address_bytes[15] == 1);
    assert(inet_ntop(AF_INET6, address_bytes, text, sizeof text) != NULL
           && !strcmp(text, "::1"));
    assert(inet_pton(AF_INET6, "2001:db8::1", address_bytes) == 1);
    assert(inet_ntop(AF_INET6, address_bytes, text, sizeof text) != NULL
           && !strcmp(text, "2001:db8::1"));
    assert(inet_pton(AF_INET6, "1:2:3:4:5:6:7:8", address_bytes) == 1);
    assert(inet_ntop(AF_INET6, address_bytes, text, sizeof text) != NULL
           && !strcmp(text, "1:2:3:4:5:6:7:8"));
    assert(inet_pton(AF_INET6, ":::", address_bytes) == 0);
    assert(inet_ntop(AF_INET6, address_bytes, text, 2) == NULL
           && error_slot == ENOSPC);

    int option_socket6 = socket(AF_INET6, SOCK_STREAM, 0);
    assert(option_socket6 >= 0);
    assert(bind(option_socket6, (const struct sockaddr *)&address6,
                sizeof address6) == 0);
    assert(listen(option_socket6, 1) == 0);
    int reuse6 = 1;
    assert(setsockopt(option_socket6, SOL_SOCKET, SO_REUSEADDR, &reuse6,
                      sizeof reuse6) == 0);
    int option6 = 0;
    socklen_t option6_length = sizeof option6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_DOMAIN, &option6,
                      &option6_length) == 0 && option6 == AF_INET6);
    option6_length = sizeof option6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_TYPE, &option6,
                      &option6_length) == 0 && option6 == SOCK_STREAM);
    option6_length = sizeof option6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_PROTOCOL, &option6,
                      &option6_length) == 0 && option6 == IPPROTO_TCP);
    option6_length = sizeof option6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_ACCEPTCONN, &option6,
                      &option6_length) == 0 && option6 == 1);
    option6_length = sizeof option6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_REUSEADDR, &option6,
                      &option6_length) == 0 && option6 == 1);
    option6_length = sizeof option6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_ERROR, &option6,
                      &option6_length) == 0 && option6 == 0);
    struct timeval timeout6 = {1, 500000};
    assert(setsockopt(option_socket6, SOL_SOCKET, SO_RCVTIMEO, &timeout6,
                      sizeof timeout6) == 0);
    struct timeval read_timeout6;
    socklen_t timeout6_length = sizeof read_timeout6;
    assert(getsockopt(option_socket6, SOL_SOCKET, SO_RCVTIMEO, &read_timeout6,
                      &timeout6_length) == 0
           && read_timeout6.tv_sec == 1 && read_timeout6.tv_usec == 500000);
    assert(orb_socket6_close(option_socket6) == 0);

    int datagram6 = socket(AF_INET6, SOCK_DGRAM, 0);
    assert(datagram6 >= 0);
    assert(bind(datagram6, (const struct sockaddr *)&address6,
                sizeof address6) == 0);
    option6_length = sizeof option6;
    assert(getsockopt(datagram6, SOL_SOCKET, SO_TYPE, &option6,
                      &option6_length) == 0 && option6 == SOCK_DGRAM);
    option6_length = sizeof option6;
    assert(getsockopt(datagram6, SOL_SOCKET, SO_PROTOCOL, &option6,
                      &option6_length) == 0 && option6 == IPPROTO_UDP);
    assert(sendto(datagram6, "u", 1, 0, (const struct sockaddr *)&address6,
                  sizeof address6) == 1);
    struct sockaddr_in6 source6;
    socklen_t source6_length = sizeof source6;
    char udp6_byte = 0;
    assert(recvfrom(datagram6, &udp6_byte, 1, 0,
                    (struct sockaddr *)&source6, &source6_length) == 1
           && udp6_byte == 'U');
    assert(source6.sin6_family == AF_INET6 && ntohs(source6.sin6_port) == 12345);
    assert(connect(datagram6, (const struct sockaddr *)&address6,
                   sizeof address6) == 0);
    assert(send(datagram6, "u", 1, 0) == 1);
    assert(recv(datagram6, &udp6_byte, 1, 0) == 1 && udp6_byte == 'U');
    assert(orb_socket6_close(datagram6) == 0);
    return 0;
}
