#ifndef ORBITA_FREESTANDING_NETDB_H
#define ORBITA_FREESTANDING_NETDB_H

#include <sys/socket.h>

#ifdef __cplusplus
extern "C" {
#endif

struct addrinfo {
    int ai_flags;
    int ai_family;
    int ai_socktype;
    int ai_protocol;
    socklen_t ai_addrlen;
    struct sockaddr *ai_addr;
    char *ai_canonname;
    struct addrinfo *ai_next;
};

#define AI_PASSIVE 0x0001
#define AI_CANONNAME 0x0002
#define AI_NUMERICHOST 0x0004
#define AI_V4MAPPED 0x0008
#define AI_ALL 0x0010
#define AI_ADDRCONFIG 0x0020
#define AI_NUMERICSERV 0x0400

#define NI_NOFQDN 0x01
#define NI_NUMERICHOST 0x02
#define NI_NAMEREQD 0x04
#define NI_NUMERICSERV 0x08
#define NI_DGRAM 0x10

#define EAI_BADFLAGS -1
#define EAI_NONAME -2
#define EAI_AGAIN -3
#define EAI_FAIL -4
#define EAI_FAMILY -6
#define EAI_SOCKTYPE -7
#define EAI_SERVICE -8
#define EAI_MEMORY -10
#define EAI_SYSTEM -11
#define EAI_OVERFLOW -12

/* Resolve a numeric host or an IPv4 name (through orb_socket_resolve) into
 * a heap list of sockaddr entries.
 *
 * Supported flags: AI_PASSIVE, AI_CANONNAME, AI_NUMERICHOST, AI_NUMERICSERV,
 * AI_V4MAPPED (AF_INET6 only) and AI_ADDRCONFIG (ignored). AI_ALL and any
 * other flag return EAI_BADFLAGS. The service must be numeric or NULL;
 * there is no /etc/services database. AF_UNSPEC yields the one family that
 * was resolved. ai_socktype 0 produces stream and datagram entries.
 * Reverse names are never queried: getnameinfo always formats numbers.
 * Release the list with freeaddrinfo(). */
int getaddrinfo(const char *node, const char *service,
                const struct addrinfo *hints, struct addrinfo **result);
void freeaddrinfo(struct addrinfo *result);
const char *gai_strerror(int code);

/* Format a numeric host and service. Flags are accepted for source
 * compatibility; NI_NUMERICHOST/NI_NUMERICSERV are always satisfied because
 * no reverse DNS or service database exists. Returns 0, EAI_FAIL,
 * EAI_FAMILY or EAI_OVERFLOW. */
int getnameinfo(const struct sockaddr *address, socklen_t address_length,
                char *host, socklen_t host_length,
                char *service, socklen_t service_length, int flags);

#ifdef __cplusplus
}
#endif

#endif
