/* POSIX getaddrinfo/getnameinfo for the Orbita SDK.
 *
 * Host names come from the kernel resolver (IPv4 only); numeric IPv6 and
 * services are parsed locally. There is no reverse DNS and no services
 * database, so getnameinfo always prints numbers. */
#include <arpa/inet.h>
#include <netdb.h>
#include <netinet/in.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>

#include "orbita.h"

#define SUPPORTED_FLAGS                                                        \
    (AI_PASSIVE | AI_CANONNAME | AI_NUMERICHOST | AI_NUMERICSERV |             \
     AI_V4MAPPED | AI_ADDRCONFIG)

static int parse_service(const char *service, uint16_t *port) {
    if (service == NULL) {
        *port = 0;
        return 1;
    }
    if (*service == '\0') return 0;
    uint32_t value = 0;
    for (const char *cursor = service; *cursor != '\0'; ++cursor) {
        if (*cursor < '0' || *cursor > '9') return 0;
        value = value * 10u + (uint32_t)(*cursor - '0');
        if (value > 65535u) return 0;
    }
    *port = (uint16_t)value;
    return 1;
}

static void fill_v4(struct sockaddr_in *address, in_addr_t network_order,
                    uint16_t port) {
    memset(address, 0, sizeof *address);
    address->sin_family = AF_INET;
    address->sin_port = htons(port);
    address->sin_addr.s_addr = network_order;
}

static void fill_v6(struct sockaddr_in6 *address, const struct in6_addr *value,
                    uint16_t port) {
    memset(address, 0, sizeof *address);
    address->sin6_family = AF_INET6;
    address->sin6_port = htons(port);
    address->sin6_addr = *value;
}

static void map_v4(struct in6_addr *target, const struct in_addr *source) {
    memset(target, 0, sizeof *target);
    target->s6_addr[10] = 0xff;
    target->s6_addr[11] = 0xff;
    memcpy(&target->s6_addr[12], &source->s_addr, 4);
}

int getaddrinfo(const char *node, const char *service,
                const struct addrinfo *hints, struct addrinfo **result) {
    if (result == NULL) return EAI_FAIL;
    *result = NULL;
    struct addrinfo defaults;
    memset(&defaults, 0, sizeof defaults);
    if (hints == NULL) hints = &defaults;
    if ((hints->ai_flags & ~SUPPORTED_FLAGS) != 0) return EAI_BADFLAGS;
    if (hints->ai_family != AF_UNSPEC && hints->ai_family != AF_INET &&
        hints->ai_family != AF_INET6)
        return EAI_FAMILY;
    uint16_t port = 0;
    if (!parse_service(service, &port)) return EAI_SERVICE;

    int socktypes[2];
    int protocols[2];
    int type_count = 0;
    if (hints->ai_socktype == 0) {
        socktypes[0] = SOCK_STREAM;
        protocols[0] = IPPROTO_TCP;
        socktypes[1] = SOCK_DGRAM;
        protocols[1] = IPPROTO_UDP;
        type_count = 2;
    } else if (hints->ai_socktype == SOCK_STREAM) {
        socktypes[0] = SOCK_STREAM;
        protocols[0] = IPPROTO_TCP;
        type_count = 1;
    } else if (hints->ai_socktype == SOCK_DGRAM) {
        socktypes[0] = SOCK_DGRAM;
        protocols[0] = IPPROTO_UDP;
        type_count = 1;
    } else {
        return EAI_SOCKTYPE;
    }

    int have_v4 = 0;
    int have_v6 = 0;
    struct in_addr v4;
    struct in6_addr v6;
    memset(&v4, 0, sizeof v4);
    memset(&v6, 0, sizeof v6);
    if (node == NULL) {
        if ((hints->ai_flags & AI_PASSIVE) == 0) return EAI_NONAME;
        if (hints->ai_family != AF_INET6) have_v4 = 1;
        if (hints->ai_family != AF_INET) have_v6 = 1;
    } else if (inet_pton(AF_INET, node, &v4) == 1) {
        have_v4 = 1;
    } else if (inet_pton(AF_INET6, node, &v6) == 1) {
        have_v6 = 1;
    } else {
        if ((hints->ai_flags & AI_NUMERICHOST) != 0) return EAI_NONAME;
        const int64_t resolved = orb_socket_resolve(node, strlen(node));
        if (resolved < 0) return EAI_NONAME;
        v4.s_addr = htonl((uint32_t)resolved);
        have_v4 = 1;
    }

    if (hints->ai_family == AF_INET) {
        if (!have_v4) return EAI_NONAME;
        have_v6 = 0;
    } else if (hints->ai_family == AF_INET6) {
        if (!have_v6) {
            if (have_v4 && (hints->ai_flags & AI_V4MAPPED) != 0) {
                map_v4(&v6, &v4);
                have_v6 = 1;
                have_v4 = 0;
            } else {
                return EAI_NONAME;
            }
        } else {
            have_v4 = 0;
        }
    } else if (node != NULL && have_v4) {
        have_v6 = 0;
    }

    struct addrinfo *head = NULL;
    struct addrinfo **tail = &head;
    int families[2];
    int family_count = 0;
    if (have_v4) families[family_count++] = AF_INET;
    if (have_v6) families[family_count++] = AF_INET6;
    if (family_count == 0) return EAI_NONAME;

    for (int family = 0; family < family_count; ++family) {
        for (int type = 0; type < type_count; ++type) {
            struct addrinfo *entry = calloc(1, sizeof *entry);
            if (entry == NULL) {
                freeaddrinfo(head);
                return EAI_MEMORY;
            }
            entry->ai_flags = hints->ai_flags;
            entry->ai_family = families[family];
            entry->ai_socktype = socktypes[type];
            entry->ai_protocol = hints->ai_protocol != 0 ? hints->ai_protocol
                                                         : protocols[type];
            if (families[family] == AF_INET) {
                struct sockaddr_in *address = malloc(sizeof *address);
                if (address == NULL) {
                    free(entry);
                    freeaddrinfo(head);
                    return EAI_MEMORY;
                }
                fill_v4(address, v4.s_addr, port);
                entry->ai_addr = (struct sockaddr *)address;
                entry->ai_addrlen = sizeof *address;
            } else {
                struct sockaddr_in6 *address = malloc(sizeof *address);
                if (address == NULL) {
                    free(entry);
                    freeaddrinfo(head);
                    return EAI_MEMORY;
                }
                fill_v6(address, &v6, port);
                entry->ai_addr = (struct sockaddr *)address;
                entry->ai_addrlen = sizeof *address;
            }
            if (head == NULL && node != NULL &&
                (hints->ai_flags & AI_CANONNAME) != 0) {
                const size_t length = strlen(node);
                entry->ai_canonname = malloc(length + 1);
                if (entry->ai_canonname == NULL) {
                    free(entry->ai_addr);
                    free(entry);
                    freeaddrinfo(head);
                    return EAI_MEMORY;
                }
                memcpy(entry->ai_canonname, node, length + 1);
            }
            *tail = entry;
            tail = &entry->ai_next;
        }
    }
    *result = head;
    return 0;
}

void freeaddrinfo(struct addrinfo *result) {
    while (result != NULL) {
        struct addrinfo *next = result->ai_next;
        free(result->ai_addr);
        free(result->ai_canonname);
        free(result);
        result = next;
    }
}

const char *gai_strerror(int code) {
    switch (code) {
        case 0: return "no error";
        case EAI_BADFLAGS: return "invalid flags";
        case EAI_NONAME: return "name or service not known";
        case EAI_AGAIN: return "temporary failure in name resolution";
        case EAI_FAIL: return "non-recoverable failure in name resolution";
        case EAI_FAMILY: return "address family not supported";
        case EAI_SOCKTYPE: return "socket type not supported";
        case EAI_SERVICE: return "service not supported";
        case EAI_MEMORY: return "memory allocation failure";
        case EAI_SYSTEM: return "system error";
        case EAI_OVERFLOW: return "result buffer too small";
        default: return "unknown getaddrinfo error";
    }
}

static int format_port(char *out, socklen_t size, uint16_t port) {
    char digits[6];
    int count = 0;
    do {
        digits[count++] = (char)('0' + port % 10u);
        port /= 10u;
    } while (port != 0u);
    if ((socklen_t)(count + 1) > size) return 0;
    for (int i = 0; i < count; ++i) out[i] = digits[count - 1 - i];
    out[count] = '\0';
    return 1;
}

int getnameinfo(const struct sockaddr *address, socklen_t address_length,
                char *host, socklen_t host_length,
                char *service, socklen_t service_length, int flags) {
    (void)flags;
    if (address == NULL) return EAI_FAIL;
    uint16_t port = 0;
    if (address->sa_family == AF_INET) {
        if (address_length < (socklen_t)sizeof(struct sockaddr_in))
            return EAI_FAIL;
        const struct sockaddr_in *in = (const struct sockaddr_in *)address;
        if (host != NULL && host_length != 0) {
            if (inet_ntop(AF_INET, &in->sin_addr, host, host_length) == NULL) {
                return EAI_OVERFLOW;
            }
        }
        port = ntohs(in->sin_port);
    } else if (address->sa_family == AF_INET6) {
        if (address_length < (socklen_t)sizeof(struct sockaddr_in6))
            return EAI_FAIL;
        const struct sockaddr_in6 *in6 = (const struct sockaddr_in6 *)address;
        if (host != NULL && host_length != 0) {
            if (inet_ntop(AF_INET6, &in6->sin6_addr, host, host_length) == NULL) {
                return EAI_OVERFLOW;
            }
        }
        port = ntohs(in6->sin6_port);
    } else {
        return EAI_FAMILY;
    }
    if (service != NULL && service_length != 0) {
        if (!format_port(service, service_length, port)) return EAI_OVERFLOW;
    }
    return 0;
}
