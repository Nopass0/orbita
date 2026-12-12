#ifndef ORBITA_ARPA_INET_H
#define ORBITA_ARPA_INET_H

/* IPv4 text/byte-order helpers. The target is little-endian x86-64. */
#include <netinet/in.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

static inline uint16_t htons(uint16_t value)
{
    return (uint16_t)((value >> 8) | (value << 8));
}

static inline uint16_t ntohs(uint16_t value)
{
    return htons(value);
}

static inline uint32_t htonl(uint32_t value)
{
    return ((value & 0x000000ffu) << 24) | ((value & 0x0000ff00u) << 8)
        | ((value & 0x00ff0000u) >> 8) | ((value & 0xff000000u) >> 24);
}

static inline uint32_t ntohl(uint32_t value)
{
    return htonl(value);
}

/* Parse or format dotted-decimal IPv4. inet_addr returns network byte order
 * or INADDR_BROADCAST (0xffffffff) for an invalid string. inet_ntoa uses a
 * static buffer and is not reentrant. */
in_addr_t inet_addr(const char *text);
int inet_aton(const char *text, struct in_addr *address);
char *inet_ntoa(struct in_addr address);
/* AF_INET and AF_INET6 text/binary conversion. inet_pton returns 1, 0 for an
 * invalid string, or -1 with errno. inet_ntop returns dst or NULL with errno
 * ENOSPC/EAFNOSUPPORT. */
int inet_pton(int af, const char *src, void *dst);
const char *inet_ntop(int af, const void *src, char *dst, socklen_t size);

#ifdef __cplusplus
}
#endif

#endif
