#ifndef ORBITA_TEST_NETDB_RING3_PROBE_H
#define ORBITA_TEST_NETDB_RING3_PROBE_H

#include <netdb.h>
#include <netinet/in.h>
#include <string.h>

/* One fixed record provided by the isolated FD fixture, never public DNS. */
static int fd_local_dns_contract(void) {
    struct addrinfo hints;
    struct addrinfo *resolved = NULL;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_NUMERICSERV;
    if (getaddrinfo("orbita.test", "47411", &hints, &resolved) != 0 ||
        resolved == NULL) return 0;
    char host[16] = "";
    char service[6] = "";
    const int ok = resolved->ai_family == AF_INET &&
        resolved->ai_socktype == SOCK_STREAM && resolved->ai_addr != NULL &&
        resolved->ai_addrlen == sizeof(struct sockaddr_in) && resolved->ai_next == NULL &&
        getnameinfo(resolved->ai_addr, resolved->ai_addrlen,
            host, sizeof host, service, sizeof service,
            NI_NUMERICHOST | NI_NUMERICSERV) == 0 &&
        strcmp(host, "10.0.2.2") == 0 && strcmp(service, "47411") == 0;
    freeaddrinfo(resolved);
    if (!ok) return 0;
    hints.ai_flags |= AI_NUMERICHOST;
    resolved = NULL;
    const int numeric_only = getaddrinfo("orbita.test", "47411", &hints, &resolved);
    if (resolved != NULL) {
        freeaddrinfo(resolved);
        return 0;
    }
    return numeric_only == EAI_NONAME;
}

#endif
