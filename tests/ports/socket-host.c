/* Exercise the POSIX socket facade against a small ABI mock. */
#include <assert.h>
#undef assert
#define assert(condition) do { if (!(condition)) return __LINE__; } while (0)
#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>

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
int64_t orb_socket_accept(uint64_t listener) {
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

    int client = socket(AF_INET, SOCK_STREAM, 0);
    assert(client >= 0);
    assert(connect(client, (const struct sockaddr *)&address, sizeof address) == 0);
    assert(last_connect_address == 0x7f000001u && last_connect_port == 12345);

    struct sockaddr_in peer;
    socklen_t peer_length = sizeof peer;
    int accepted = accept(listener, (struct sockaddr *)&peer, &peer_length);
    assert(accepted >= 0);
    assert(peer.sin_family == AF_INET && ntohs(peer.sin_port) == 12345);
    assert(peer_length == sizeof peer);
    assert(getpeername(accepted, (struct sockaddr *)&peer, &peer_length) == 0);
    assert(ntohs(peer.sin_port) == 12345);

    assert(shutdown(client, SHUT_WR) == 0 && last_shutdown_directions == 2);
    assert(orb_posix_socket_close_fd(accepted) == 0
           && last_closed_token == 0x40000002);
    assert(orb_posix_socket_close_fd(client) == 0);
    assert(orb_posix_socket_close_fd(listener) == 0);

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
    assert(connect(datagram, (const struct sockaddr *)&udp_address,
                   sizeof udp_address) == 0);
    assert(last_udp_connect_address == 0x7f000001u
           && last_udp_connect_port == 23456);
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
    return 0;
}
