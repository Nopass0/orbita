#ifndef ORBITA_SYS_SOCKET_H
#define ORBITA_SYS_SOCKET_H

/* POSIX socket surface over Orbita's encoded socket descriptors.
 *
 * `socket()` creates a logical fd; bind/connect/listen attach the kernel
 * endpoint. The descriptor space is distinct from file tokens. */
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uint16_t sa_family_t;
typedef uint32_t socklen_t;

#define AF_UNSPEC 0
#define AF_INET 2
#define AF_INET6 10

#define SOCK_STREAM 1
#define SOCK_DGRAM 2

#define SOL_SOCKET 1
#define SO_REUSEADDR 2
#define SO_TYPE 3
#define SO_SNDBUF 7
#define SO_RCVBUF 8
#define SO_LINGER 13

struct linger {
    int l_onoff;
    int l_linger;
};
#define SO_ERROR 4
#define SO_KEEPALIVE 9
#define SO_OOBINLINE 10
#define SO_RCVTIMEO 20
#define SO_SNDTIMEO 21
#define SO_ACCEPTCONN 30
#define SO_PROTOCOL 38
#define SO_DOMAIN 39

#define SHUT_RD 0
#define SHUT_WR 1
#define SHUT_RDWR 2

#define SOMAXCONN 8

#define MSG_OOB 0x1
#define MSG_PEEK 0x2
#define MSG_DONTWAIT 0x40
#define MSG_WAITALL 0x100
#define MSG_NOSIGNAL 0x4000

struct sockaddr {
    sa_family_t sa_family;
    char sa_data[14];
};

struct sockaddr_storage {
    sa_family_t ss_family;
    char __orbita_padding[126];
};

ssize_t send(int sockfd, const void *buf, size_t len, int flags);
ssize_t recv(int sockfd, void *buf, size_t len, int flags);
ssize_t sendto(int sockfd, const void *buf, size_t len, int flags,
               const struct sockaddr *dest_addr, socklen_t addrlen);
ssize_t recvfrom(int sockfd, void *buf, size_t len, int flags,
                 struct sockaddr *src_addr, socklen_t *addrlen);

int socket(int domain, int type, int protocol);
int bind(int sockfd, const struct sockaddr *addr, socklen_t addrlen);
int connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen);
int listen(int sockfd, int backlog);
int accept(int sockfd, struct sockaddr *addr, socklen_t *addrlen);
int getsockname(int sockfd, struct sockaddr *addr, socklen_t *addrlen);
int getpeername(int sockfd, struct sockaddr *addr, socklen_t *addrlen);
int shutdown(int sockfd, int how);
int setsockopt(int sockfd, int level, int optname, const void *optval,
               socklen_t optlen);
int getsockopt(int sockfd, int level, int optname, void *optval,
               socklen_t *optlen);

/* Internal AF_INET6 facade used by the POSIX entry points. */
int orb_socket6_create(int type);
int orb_socket6_bind(int sockfd, const struct sockaddr *addr, socklen_t addrlen);
int orb_socket6_connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen);
int orb_socket6_listen(int sockfd, int backlog);
int orb_socket6_accept(int sockfd, struct sockaddr *addr, socklen_t *addrlen);
int orb_socket6_getsockname(int sockfd, struct sockaddr *addr, socklen_t *addrlen);
int orb_socket6_getpeername(int sockfd, struct sockaddr *addr, socklen_t *addrlen);
int orb_socket6_shutdown(int sockfd, int how);
int orb_socket6_setsockopt(int sockfd, int level, int optname,
                           const void *optval, socklen_t optlen);
int orb_socket6_getsockopt(int sockfd, int level, int optname,
                           void *optval, socklen_t *optlen);
ssize_t orb_socket6_send(int sockfd, const void *buf, size_t len, int flags);
ssize_t orb_socket6_recv(int sockfd, void *buf, size_t len, int flags);
ssize_t orb_socket6_sendto(int sockfd, const void *buf, size_t len, int flags,
                           const struct sockaddr *destination,
                           socklen_t addrlen);
ssize_t orb_socket6_recvfrom(int sockfd, void *buf, size_t len, int flags,
                             struct sockaddr *source, socklen_t *addrlen);

#ifdef __cplusplus
}
#endif

#endif
