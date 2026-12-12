#ifndef ORBITA_NETINET_IN_H
#define ORBITA_NETINET_IN_H

#include <stdint.h>
#include <sys/socket.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uint16_t in_port_t;
typedef uint32_t in_addr_t;

struct in_addr {
    in_addr_t s_addr; /* network byte order */
};

struct sockaddr_in {
    sa_family_t sin_family;
    in_port_t sin_port; /* network byte order */
    struct in_addr sin_addr;
    unsigned char sin_zero[8];
};

#define INADDR_ANY ((in_addr_t)0)
#define INADDR_BROADCAST ((in_addr_t)0xffffffffu)

#define IPPROTO_IP 0
#define IP_TTL 2
#define IPPROTO_TCP 6
#define IPPROTO_UDP 17

#ifdef __cplusplus
}
#endif

#endif
