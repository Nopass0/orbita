/* IPv4/IPv6 text conversions for the freestanding Orbita SDK.
 *
 * These used to live in socket.c; they are independent of the socket
 * facade so programs and tests can link only the converters. */
#include <arpa/inet.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>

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
        char buffer[16];
        size_t used = 0;
        for (int part = 0; part < 4; ++part) {
            unsigned int value = bytes[part];
            if (value >= 100) buffer[used++] = (char)('0' + value / 100);
            if (value >= 10) buffer[used++] = (char)('0' + (value / 10) % 10);
            buffer[used++] = (char)('0' + value % 10);
            if (part != 3) buffer[used++] = '.';
        }
        buffer[used] = '\0';
        if (used + 1 > size) {
            errno = ENOSPC;
            return NULL;
        }
        memcpy(dst, buffer, used + 1);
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
