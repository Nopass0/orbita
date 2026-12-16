/* Host check of getaddrinfo/getnameinfo with a mocked resolver. */
#include <arpa/inet.h>
#include <assert.h>
#include <netdb.h>
#include <netinet/in.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>

#include "orbita.h"

static const char services_text[] =
    "# test services\n"
    "http 80/tcp www\n"
    "orbita 47321/tcp\n"
    "orbita 47321/udp\n";

int64_t orb_test_orb_socket_resolve(const char *name, size_t length) {
    (void)length;
    if (strcmp(name, "example.test") == 0 ||
        strcmp(name, "v4only.test") == 0) return 0x0a000202; /* 10.0.2.2 */
    return -2;
}

int64_t orb_test_orb_dns_resolve_host(const char *name, size_t length,
                                      void *out, size_t capacity) {
    (void)length;
    if (strcmp(name, "multi.test") == 0) {
        static const unsigned char records[] = {
            4, 4, 10, 0, 2, 2,
            4, 4, 10, 0, 2, 3,
        };
        if (capacity < sizeof records) return -1;
        memcpy(out, records, sizeof records);
        return (int64_t)sizeof records;
    }
    if (strcmp(name, "example.test") != 0) return -2;
    static const unsigned char records[] = {
        4, 4, 10, 0, 2, 2,
        6, 16, 0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 2,
    };
    if (capacity < sizeof records) return -1;
    memcpy(out, records, sizeof records);
    return (int64_t)sizeof records;
}

int64_t orb_test_orb_dns_resolve_ptr(uint32_t address, void *out,
                                     size_t capacity) {
    if (address != 0x0a000202u) return -2;
    static const char name[] = "example.test";
    if (capacity < sizeof name - 1) return -1;
    memcpy(out, name, sizeof name - 1);
    return (int64_t)(sizeof name - 1);
}

int64_t orb_test_orb_dns_resolve_ptr6(const void *address, void *out,
                                      size_t capacity) {
    static const unsigned char expected[16] = {
        0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2,
    };
    if (memcmp(address, expected, 16) != 0) return -2;
    static const char name[] = "example.test";
    if (capacity < sizeof name - 1) return -1;
    memcpy(out, name, sizeof name - 1);
    return (int64_t)(sizeof name - 1);
}

int64_t orb_test_orb_fs_read_into(const char *path, size_t path_length,
                                  void *out, size_t capacity) {
    (void)path_length;
    if (strcmp(path, "/etc/services") != 0) return -2;
    const size_t needed = sizeof services_text - 1;
    if (out == NULL && capacity == 0) return (int64_t)needed;
    if (capacity < needed) return -1;
    memcpy(out, services_text, needed);
    return (int64_t)needed;
}

static const struct sockaddr_in *as_v4(const struct addrinfo *entry) {
    assert(entry->ai_family == AF_INET);
    assert(entry->ai_addrlen == sizeof(struct sockaddr_in));
    return (const struct sockaddr_in *)entry->ai_addr;
}

static const struct sockaddr_in6 *as_v6(const struct addrinfo *entry) {
    assert(entry->ai_family == AF_INET6);
    assert(entry->ai_addrlen == sizeof(struct sockaddr_in6));
    return (const struct sockaddr_in6 *)entry->ai_addr;
}

static void numeric_addresses(void) {
    struct addrinfo hints;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo *list = NULL;
    assert(getaddrinfo("127.0.0.1", "8080", &hints, &list) == 0);
    assert(list != NULL && list->ai_next == NULL);
    assert(list->ai_socktype == SOCK_STREAM && list->ai_protocol == IPPROTO_TCP);
    const struct sockaddr_in *address = as_v4(list);
    assert(address->sin_family == AF_INET && ntohs(address->sin_port) == 8080);
    char text[32];
    assert(inet_ntop(AF_INET, &address->sin_addr, text, sizeof text) != NULL);
    assert(strcmp(text, "127.0.0.1") == 0);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET6;
    hints.ai_socktype = SOCK_DGRAM;
    assert(getaddrinfo("::1", NULL, &hints, &list) == 0);
    assert(list->ai_socktype == SOCK_DGRAM && list->ai_protocol == IPPROTO_UDP);
    const struct sockaddr_in6 *address6 = as_v6(list);
    assert(ntohs(address6->sin6_port) == 0);
    assert(inet_ntop(AF_INET6, &address6->sin6_addr, text, sizeof text) != NULL);
    assert(strcmp(text, "::1") == 0);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_socktype = SOCK_STREAM;
    assert(getaddrinfo("127.0.0.1", "53", &hints, &list) == 0);
    assert(list->ai_next == NULL && as_v4(list)->sin_family == AF_INET);
    freeaddrinfo(list);
}

static void wildcard_addresses(void) {
    struct addrinfo hints;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_PASSIVE;
    struct addrinfo *list = NULL;
    assert(getaddrinfo(NULL, "0", &hints, &list) == 0);
    assert(as_v4(list)->sin_addr.s_addr == htonl(INADDR_ANY));
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET6;
    hints.ai_socktype = SOCK_DGRAM;
    hints.ai_flags = AI_PASSIVE;
    assert(getaddrinfo(NULL, NULL, &hints, &list) == 0);
    const struct sockaddr_in6 *address6 = as_v6(list);
    for (int i = 0; i < 16; ++i) assert(address6->sin6_addr.s6_addr[i] == 0);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    assert(getaddrinfo(NULL, NULL, &hints, &list) == EAI_NONAME);
}

static void resolver_names(void) {
    struct addrinfo hints;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_CANONNAME;
    struct addrinfo *list = NULL;
    assert(getaddrinfo("example.test", "443", &hints, &list) == 0);
    assert(as_v4(list)->sin_addr.s_addr == htonl(0x0a000202));
    assert(list->ai_canonname != NULL && strcmp(list->ai_canonname, "example.test") == 0);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_flags = AI_NUMERICHOST;
    assert(getaddrinfo("example.test", NULL, &hints, &list) == EAI_NONAME);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET6;
    assert(getaddrinfo("v4only.test", NULL, &hints, &list) == EAI_NONAME);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET6;
    hints.ai_flags = AI_V4MAPPED;
    hints.ai_socktype = SOCK_STREAM;
    assert(getaddrinfo("v4only.test", NULL, &hints, &list) == 0);
    const struct sockaddr_in6 *mapped = as_v6(list);
    assert(mapped->sin6_addr.s6_addr[10] == 0xff && mapped->sin6_addr.s6_addr[11] == 0xff);
    assert(mapped->sin6_addr.s6_addr[12] == 10 && mapped->sin6_addr.s6_addr[13] == 0 &&
           mapped->sin6_addr.s6_addr[14] == 2 && mapped->sin6_addr.s6_addr[15] == 2);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    assert(getaddrinfo("missing.test", NULL, &hints, &list) == EAI_NONAME);
}

static void multiple_types_and_errors(void) {
    struct addrinfo hints;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    struct addrinfo *list = NULL;
    assert(getaddrinfo("127.0.0.1", "7", &hints, &list) == 0);
    assert(list != NULL && list->ai_next != NULL && list->ai_next->ai_next == NULL);
    assert(list->ai_socktype == SOCK_STREAM);
    assert(list->ai_next->ai_socktype == SOCK_DGRAM);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_ALL;
    assert(getaddrinfo("127.0.0.1", NULL, &hints, &list) == EAI_BADFLAGS);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = 99;
    assert(getaddrinfo("127.0.0.1", NULL, &hints, &list) == EAI_FAMILY);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = 99;
    assert(getaddrinfo("127.0.0.1", NULL, &hints, &list) == EAI_SOCKTYPE);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    assert(getaddrinfo("127.0.0.1", "nosuchservice", &hints, &list) == EAI_SERVICE);
    assert(getaddrinfo("127.0.0.1", "65536", &hints, &list) == EAI_SERVICE);
}

static void full_resolver(void) {
    struct addrinfo hints;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET6;
    hints.ai_socktype = SOCK_DGRAM;
    struct addrinfo *list = NULL;
    assert(getaddrinfo("example.test", "orbita", &hints, &list) == 0);
    const struct sockaddr_in6 *address6 = as_v6(list);
    assert(ntohs(address6->sin6_port) == 47321);
    assert(address6->sin6_addr.s6_addr[0] == 0x20 &&
           address6->sin6_addr.s6_addr[15] == 2);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_socktype = SOCK_STREAM;
    assert(getaddrinfo("example.test", "http", &hints, &list) == 0);
    int v4_count = 0;
    int v6_count = 0;
    for (struct addrinfo *entry = list; entry != NULL; entry = entry->ai_next) {
        if (entry->ai_family == AF_INET) ++v4_count;
        if (entry->ai_family == AF_INET6) ++v6_count;
        if (entry->ai_family == AF_INET)
            assert(as_v4(entry)->sin_port == htons(80));
    }
    assert(v4_count == 1 && v6_count == 1);
    freeaddrinfo(list);

    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    assert(getaddrinfo("multi.test", NULL, &hints, &list) == 0);
    int addresses = 0;
    for (struct addrinfo *entry = list; entry != NULL; entry = entry->ai_next) {
        ++addresses;
        assert(entry->ai_family == AF_INET);
    }
    assert(addresses == 2);
    freeaddrinfo(list);

    struct sockaddr_in reverse;
    memset(&reverse, 0, sizeof reverse);
    reverse.sin_family = AF_INET;
    reverse.sin_port = htons(47321);
    assert(inet_pton(AF_INET, "10.0.2.2", &reverse.sin_addr) == 1);
    char host[64];
    char service[32];
    assert(getnameinfo((const struct sockaddr *)&reverse, sizeof reverse,
                       host, sizeof host, service, sizeof service, 0) == 0);
    assert(strcmp(host, "example.test") == 0);
    assert(strcmp(service, "orbita") == 0);
    assert(getnameinfo((const struct sockaddr *)&reverse, sizeof reverse,
                       host, sizeof host, service, sizeof service,
                       NI_NUMERICHOST | NI_NUMERICSERV) == 0);
    assert(strcmp(host, "10.0.2.2") == 0 && strcmp(service, "47321") == 0);
    reverse.sin_addr.s_addr = htonl(0x0a000299);
    assert(getnameinfo((const struct sockaddr *)&reverse, sizeof reverse,
                       host, sizeof host, service, sizeof service,
                       NI_NAMEREQD) == EAI_NONAME);
    assert(getnameinfo((const struct sockaddr *)&reverse, sizeof reverse,
                       host, sizeof host, service, sizeof service, 0) == 0);
    assert(strcmp(host, "10.0.2.153") == 0);

    struct sockaddr_in6 reverse6;
    memset(&reverse6, 0, sizeof reverse6);
    reverse6.sin6_family = AF_INET6;
    reverse6.sin6_port = htons(47321);
    assert(inet_pton(AF_INET6, "2001:db8::2", &reverse6.sin6_addr) == 1);
    assert(getnameinfo((const struct sockaddr *)&reverse6, sizeof reverse6,
                       host, sizeof host, service, sizeof service, 0) == 0);
    assert(strcmp(host, "example.test") == 0 && strcmp(service, "orbita") == 0);
    assert(getnameinfo((const struct sockaddr *)&reverse6, sizeof reverse6,
                       host, sizeof host, service, sizeof service,
                       NI_NUMERICHOST | NI_NUMERICSERV) == 0);
    assert(strcmp(host, "2001:db8::2") == 0 && strcmp(service, "47321") == 0);
    reverse6.sin6_addr.s6_addr[15] = 3;
    assert(getnameinfo((const struct sockaddr *)&reverse6, sizeof reverse6,
                       host, sizeof host, service, sizeof service,
                       NI_NAMEREQD) == EAI_NONAME);
}

static void reverse_lookup(void) {
    struct sockaddr_in address;
    memset(&address, 0, sizeof address);
    address.sin_family = AF_INET;
    address.sin_port = htons(8080);
    assert(inet_pton(AF_INET, "10.0.2.2", &address.sin_addr) == 1);
    char host[32];
    char service[8];
    assert(getnameinfo((const struct sockaddr *)&address, sizeof address,
                       host, sizeof host, service, sizeof service,
                       NI_NUMERICHOST | NI_NUMERICSERV) == 0);
    assert(strcmp(host, "10.0.2.2") == 0 && strcmp(service, "8080") == 0);

    char tiny[4];
    assert(getnameinfo((const struct sockaddr *)&address, sizeof address,
                       tiny, sizeof tiny, service, sizeof service, 0) == EAI_OVERFLOW);
    assert(getnameinfo((const struct sockaddr *)&address, sizeof address,
                       host, sizeof host, tiny, sizeof tiny, 0) == EAI_OVERFLOW);
    assert(getnameinfo((const struct sockaddr *)&address, 8, host, sizeof host,
                       service, sizeof service, 0) == EAI_FAIL);

    struct sockaddr_in6 address6;
    memset(&address6, 0, sizeof address6);
    address6.sin6_family = AF_INET6;
    address6.sin6_port = htons(53);
    address6.sin6_addr.s6_addr[15] = 1;
    assert(getnameinfo((const struct sockaddr *)&address6, sizeof address6,
                       host, sizeof host, service, sizeof service, 0) == 0);
    assert(strcmp(host, "::1") == 0 && strcmp(service, "53") == 0);

    struct sockaddr unknown;
    memset(&unknown, 0, sizeof unknown);
    unknown.sa_family = 99;
    assert(getnameinfo(&unknown, sizeof unknown, host, sizeof host,
                       service, sizeof service, 0) == EAI_FAMILY);
}

int main(void) {
    numeric_addresses();
    wildcard_addresses();
    resolver_names();
    full_resolver();
    multiple_types_and_errors();
    reverse_lookup();
    assert(gai_strerror(EAI_NONAME) != NULL);
    assert(gai_strerror(12345) != NULL);
    return 0;
}

