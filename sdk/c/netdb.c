/* POSIX getaddrinfo/getnameinfo for the Orbita SDK.
 *
 * Host names come from DNS A/AAAA records (kernel resolver with EDNS0, TCP
 * fallback, search/ndots, RFC 6724 ordering and a positive cache), reverse
 * names from IPv4/IPv6 PTR records and service names from /etc/services.
 * Numeric IPv4/IPv6, numeric services and the fixed flag set stay supported;
 * there is no DNSSEC or negative caching here. */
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
#define MAX_ADDRESSES 8

struct resolved_address {
    int family;
    unsigned char bytes[16];
};

static int read_text_file(const char *path, char **text, size_t *length) {
    const size_t path_length = strlen(path);
    size_t capacity = 512;
    while (capacity <= 16384) {
        char *buffer = malloc(capacity + 1);
        if (buffer == NULL) return 0;
        const int64_t copied = orb_fs_read_into(path, path_length, buffer, capacity);
        if (copied >= 0) {
            buffer[copied] = '\0';
            *text = buffer;
            *length = (size_t)copied;
            return 1;
        }
        free(buffer);
        if (copied != -ORB_FS_BUFFER_TOO_SMALL) return 0;
        capacity *= 2;
    }
    return 0;
}

static const char *next_token(const char *cursor, char *out, size_t capacity,
                              char *terminator) {
    while (*cursor == ' ' || *cursor == '\t') ++cursor;
    if (*cursor == '\0' || *cursor == '\n' || *cursor == '#') {
        *terminator = *cursor;
        return cursor;
    }
    size_t used = 0;
    while (*cursor != '\0' && *cursor != '\n' && *cursor != ' ' &&
           *cursor != '\t' && *cursor != '#') {
        if (used + 1 < capacity) out[used++] = *cursor;
        ++cursor;
    }
    out[used] = '\0';
    *terminator = *cursor;
    return cursor;
}

static int parse_service_port(const char *portproto, int socktype, uint16_t *port) {
    uint32_t value = 0;
    const char *cursor = portproto;
    if (*cursor == '\0') return 0;
    while (*cursor >= '0' && *cursor <= '9') {
        value = value * 10u + (uint32_t)(*cursor - '0');
        if (value > 65535u) return 0;
        ++cursor;
    }
    if (cursor == portproto || *cursor != '/') return 0;
    const char *proto = cursor + 1;
    if (socktype == SOCK_STREAM) {
        if (strcmp(proto, "tcp") != 0 && strcmp(proto, "tcp6") != 0) return 0;
    } else if (socktype == SOCK_DGRAM) {
        if (strcmp(proto, "udp") != 0 && strcmp(proto, "udp6") != 0) return 0;
    }
    *port = (uint16_t)value;
    return 1;
}

static int service_lookup(const char *name, int socktype, uint16_t *port) {
    if (name == NULL) return 0;
    char *text = NULL;
    size_t length = 0;
    if (!read_text_file("/etc/services", &text, &length)) return 0;
    (void)length;
    int found = 0;
    const char *cursor = text;
    while (*cursor != '\0' && !found) {
        char line_name[128];
        char portproto[64];
        char terminator = 0;
        const char *line = cursor;
        while (*line == ' ' || *line == '\t') ++line;
        if (*line == '\0') break;
        if (*line == '#') {
            while (*cursor != '\0' && *cursor != '\n') ++cursor;
            if (*cursor == '\n') ++cursor;
            continue;
        }
        cursor = next_token(cursor, line_name, sizeof line_name, &terminator);
        cursor = next_token(cursor, portproto, sizeof portproto, &terminator);
        uint16_t candidate = 0;
        if (parse_service_port(portproto, socktype, &candidate)) {
            int matches = strcmp(line_name, name) == 0;
            while (!matches && *cursor != '\0' && *cursor != '\n' && *cursor != '#') {
                char alias[128];
                cursor = next_token(cursor, alias, sizeof alias, &terminator);
                if (strcmp(alias, name) == 0) matches = 1;
            }
            if (matches) {
                *port = candidate;
                found = 1;
            }
        }
        while (*cursor != '\0' && *cursor != '\n') ++cursor;
        if (*cursor == '\n') ++cursor;
    }
    free(text);
    return found;
}

static int service_lookup_port(uint16_t port, int socktype, char *out,
                               size_t capacity) {
    char *text = NULL;
    size_t length = 0;
    if (!read_text_file("/etc/services", &text, &length)) return 0;
    (void)length;
    int found = 0;
    const char *cursor = text;
    while (*cursor != '\0' && !found) {
        char line_name[128];
        char portproto[64];
        char terminator = 0;
        const char *line = cursor;
        while (*line == ' ' || *line == '\t') ++line;
        if (*line == '\0') break;
        if (*line == '#') {
            while (*cursor != '\0' && *cursor != '\n') ++cursor;
            if (*cursor == '\n') ++cursor;
            continue;
        }
        cursor = next_token(cursor, line_name, sizeof line_name, &terminator);
        cursor = next_token(cursor, portproto, sizeof portproto, &terminator);
        uint16_t candidate = 0;
        if (parse_service_port(portproto, socktype, &candidate) && candidate == port) {
            const size_t name_length = strlen(line_name);
            if (name_length + 1 <= capacity) {
                memcpy(out, line_name, name_length + 1);
                found = 1;
            }
        }
        while (*cursor != '\0' && *cursor != '\n') ++cursor;
        if (*cursor == '\n') ++cursor;
    }
    free(text);
    return found;
}

static int parse_service(const char *service, int socktype, uint16_t *port) {
    if (service == NULL) {
        *port = 0;
        return 1;
    }
    if (*service == '\0') return 0;
    uint32_t value = 0;
    int numeric = 1;
    for (const char *cursor = service; *cursor != '\0'; ++cursor) {
        if (*cursor < '0' || *cursor > '9') {
            numeric = 0;
            break;
        }
        value = value * 10u + (uint32_t)(*cursor - '0');
        if (value > 65535u) return 0;
    }
    if (numeric) {
        *port = (uint16_t)value;
        return 1;
    }
    return service_lookup(service, socktype, port);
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

static int add_address(struct resolved_address *list, int *count, int family,
                       const void *bytes) {
    if (*count >= MAX_ADDRESSES) return 1;
    list[*count].family = family;
    const size_t length = family == AF_INET ? 4 : 16;
    memcpy(list[*count].bytes, bytes, length);
    ++*count;
    return 1;
}

/* Queries A and AAAA in one call and filters by family/flags. Falls back to
 * the legacy resolver when the extended operation is unavailable. */
static int resolve_name(const char *name, const struct addrinfo *hints,
                        struct resolved_address *list, int *count) {
    unsigned char records[1024];
    const int64_t used = orb_dns_resolve_host(name, strlen(name), records,
                                              sizeof records);
    if (used > 0) {
        size_t offset = 0;
        while (offset + 2 <= (size_t)used) {
            const int family = records[offset] == 6 ? AF_INET6 : AF_INET;
            const size_t length = records[offset + 1];
            if (offset + 2 + length > (size_t)used) break;
            const unsigned char *bytes = &records[offset + 2];
            if (family == AF_INET && length == 4) {
                if (hints->ai_family == AF_INET6) {
                    if ((hints->ai_flags & AI_V4MAPPED) != 0) {
                        struct in6_addr mapped;
                        struct in_addr v4;
                        memcpy(&v4.s_addr, bytes, 4);
                        map_v4(&mapped, &v4);
                        add_address(list, count, AF_INET6, &mapped);
                    }
                } else {
                    add_address(list, count, AF_INET, bytes);
                }
            } else if (family == AF_INET6 && length == 16) {
                if (hints->ai_family != AF_INET) {
                    add_address(list, count, AF_INET6, bytes);
                }
            }
            offset += 2 + length;
        }
        return *count != 0;
    }
    if (hints->ai_family == AF_INET6 &&
        (hints->ai_flags & AI_V4MAPPED) == 0)
        return 0;
    const int64_t resolved = orb_socket_resolve(name, strlen(name));
    if (resolved < 0) return 0;
    struct in_addr address;
    address.s_addr = htonl((uint32_t)resolved);
    if (hints->ai_family == AF_INET6) {
        struct in6_addr mapped;
        map_v4(&mapped, &address);
        add_address(list, count, AF_INET6, &mapped);
    } else {
        add_address(list, count, AF_INET, &address);
    }
    return 1;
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

    struct resolved_address addresses[MAX_ADDRESSES];
    int address_count = 0;
    if (node == NULL) {
        if ((hints->ai_flags & AI_PASSIVE) == 0) return EAI_NONAME;
        if (hints->ai_family != AF_INET6) {
            const struct in_addr any = {0};
            add_address(addresses, &address_count, AF_INET, &any);
        }
        if (hints->ai_family != AF_INET) {
            struct in6_addr any6;
            memset(&any6, 0, sizeof any6);
            add_address(addresses, &address_count, AF_INET6, &any6);
        }
    } else {
        struct in_addr numeric4;
        struct in6_addr numeric6;
        if (inet_pton(AF_INET, node, &numeric4) == 1) {
            if (hints->ai_family == AF_INET6) {
                if ((hints->ai_flags & AI_V4MAPPED) == 0) return EAI_NONAME;
                struct in6_addr mapped;
                map_v4(&mapped, &numeric4);
                add_address(addresses, &address_count, AF_INET6, &mapped);
            } else {
                add_address(addresses, &address_count, AF_INET, &numeric4);
            }
        } else if (inet_pton(AF_INET6, node, &numeric6) == 1) {
            if (hints->ai_family == AF_INET) return EAI_NONAME;
            add_address(addresses, &address_count, AF_INET6, &numeric6);
        } else {
            if ((hints->ai_flags & AI_NUMERICHOST) != 0) return EAI_NONAME;
            if (!resolve_name(node, hints, addresses, &address_count))
                return EAI_NONAME;
        }
    }

    if (address_count == 0) return EAI_NONAME;

    /* Resolve the service once per socket type; the port does not depend on
     * the address family. */
    uint16_t ports[2] = {0, 0};
    for (int type = 0; type < type_count; ++type) {
        int type_flags = hints->ai_flags;
        if ((type_flags & AI_NUMERICSERV) != 0) {
            if (!parse_service(service, socktypes[type], &ports[type]))
                return EAI_SERVICE;
        } else if (!parse_service(service, socktypes[type], &ports[type])) {
            return EAI_SERVICE;
        }
    }

    struct addrinfo *head = NULL;
    struct addrinfo **tail = &head;
    for (int address = 0; address < address_count; ++address) {
        for (int type = 0; type < type_count; ++type) {
            struct addrinfo *entry = calloc(1, sizeof *entry);
            if (entry == NULL) {
                freeaddrinfo(head);
                return EAI_MEMORY;
            }
            entry->ai_flags = hints->ai_flags;
            entry->ai_family = addresses[address].family;
            entry->ai_socktype = socktypes[type];
            entry->ai_protocol = hints->ai_protocol != 0 ? hints->ai_protocol
                                                         : protocols[type];
            if (addresses[address].family == AF_INET) {
                struct sockaddr_in *address_v4 = malloc(sizeof *address_v4);
                if (address_v4 == NULL) {
                    free(entry);
                    freeaddrinfo(head);
                    return EAI_MEMORY;
                }
                struct in_addr value;
                memcpy(&value.s_addr, addresses[address].bytes, 4);
                fill_v4(address_v4, value.s_addr, ports[type]);
                entry->ai_addr = (struct sockaddr *)address_v4;
                entry->ai_addrlen = sizeof *address_v4;
            } else {
                struct sockaddr_in6 *address_v6 = malloc(sizeof *address_v6);
                if (address_v6 == NULL) {
                    free(entry);
                    freeaddrinfo(head);
                    return EAI_MEMORY;
                }
                struct in6_addr value;
                memcpy(value.s6_addr, addresses[address].bytes, 16);
                fill_v6(address_v6, &value, ports[type]);
                entry->ai_addr = (struct sockaddr *)address_v6;
                entry->ai_addrlen = sizeof *address_v6;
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

static int reverse_host(uint32_t address, char *host, socklen_t host_length) {
    char buffer[256];
    const int64_t length = orb_dns_resolve_ptr(address, buffer, sizeof buffer);
    if (length <= 0 || length >= (int64_t)host_length) return 0;
    memcpy(host, buffer, (size_t)length);
    host[length] = '\0';
    return 1;
}

static int reverse_host6(const struct in6_addr *address, char *host,
                         socklen_t host_length) {
    char buffer[256];
    const int64_t length = orb_dns_resolve_ptr6(address->s6_addr, buffer, sizeof buffer);
    if (length <= 0 || length >= (int64_t)host_length) return 0;
    memcpy(host, buffer, (size_t)length);
    host[length] = '\0';
    return 1;
}

int getnameinfo(const struct sockaddr *address, socklen_t address_length,
                char *host, socklen_t host_length,
                char *service, socklen_t service_length, int flags) {
    if (address == NULL) return EAI_FAIL;
    uint16_t port = 0;
    int socktype = (flags & NI_DGRAM) != 0 ? SOCK_DGRAM : SOCK_STREAM;
    if (address->sa_family == AF_INET) {
        if (address_length < (socklen_t)sizeof(struct sockaddr_in))
            return EAI_FAIL;
        const struct sockaddr_in *in = (const struct sockaddr_in *)address;
        if (host != NULL && host_length != 0) {
            const unsigned char *bytes = (const unsigned char *)&in->sin_addr.s_addr;
            const uint32_t value = ((uint32_t)bytes[0] << 24) |
                                   ((uint32_t)bytes[1] << 16) |
                                   ((uint32_t)bytes[2] << 8) | bytes[3];
            int named = 0;
            if ((flags & NI_NUMERICHOST) == 0)
                named = reverse_host(value, host, host_length);
            if (!named) {
                if ((flags & NI_NAMEREQD) != 0) return EAI_NONAME;
                if (inet_ntop(AF_INET, &in->sin_addr, host, host_length) == NULL)
                    return EAI_OVERFLOW;
            }
        }
        port = ntohs(in->sin_port);
    } else if (address->sa_family == AF_INET6) {
        if (address_length < (socklen_t)sizeof(struct sockaddr_in6))
            return EAI_FAIL;
        const struct sockaddr_in6 *in6 = (const struct sockaddr_in6 *)address;
        if (host != NULL && host_length != 0) {
            int named = 0;
            if ((flags & NI_NUMERICHOST) == 0)
                named = reverse_host6(&in6->sin6_addr, host, host_length);
            if (!named) {
                if ((flags & NI_NAMEREQD) != 0) return EAI_NONAME;
                if (inet_ntop(AF_INET6, &in6->sin6_addr, host, host_length) == NULL)
                    return EAI_OVERFLOW;
            }
        }
        port = ntohs(in6->sin6_port);
    } else {
        return EAI_FAMILY;
    }
    if (service != NULL && service_length != 0) {
        int named = 0;
        if ((flags & NI_NUMERICSERV) == 0)
            named = service_lookup_port(port, socktype, service, service_length);
        if (!named && !format_port(service, service_length, port))
            return EAI_OVERFLOW;
    }
    return 0;
}
