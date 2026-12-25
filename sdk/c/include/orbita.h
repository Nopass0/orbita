#ifndef ORBITA_C_SDK_H
#define ORBITA_C_SDK_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Write one line of ASCII. bytes must be readable for len bytes.
 * Returns 0 after a successful ABI call; returns -1 without calling the
 * kernel for a null, oversized, or non-ASCII input. */
int orb_stdout_ascii(const char *bytes, size_t len);

/* Write raw console bytes, splitting long input at UTF-8 sequence boundaries.
 * Returns the byte count written or -1 if any kernel write fails. The kernel
 * still validates that the text is UTF-8; this is not a binary channel. */
int64_t orb_console_write(const void *bytes, size_t len);
/* Write to the independent error channel. */
int64_t orb_stderr_write(const void *bytes, size_t len);

/* Basic kernel filesystem status values. The read function negates errors. */
enum orb_fs_status {
    ORB_FS_OK = 0,
    ORB_FS_BUFFER_TOO_SMALL = 1,
    ORB_FS_NOT_FOUND = 2,
    ORB_FS_IO_ERROR = 3,
    ORB_FS_UNSUPPORTED = 4,
    ORB_FS_INVALID_ARGUMENT = 5,
    ORB_FS_BAD_DESCRIPTOR = 6,
    ORB_FS_DESCRIPTOR_LIMIT = 7,
    ORB_FS_BUSY = 8,
    ORB_SOCKET_TIMEOUT = 10,
    ORB_SOCKET_RESET = 11,
    ORB_FS_PERMISSION_DENIED = 12,
    ORB_FS_INTERRUPTED = 13,
    ORB_FS_ALREADY_EXISTS = 14
};

/* Read one whole file without allocating. path must name a UTF-8 path and be
 * readable for path_len bytes. out must be writable for capacity bytes
 * (it may be NULL when capacity is zero). The output must not overlap path.
 * Returns bytes written, zero for an empty file, or a negative orb_fs_status.
 * No partial bytes are written when capacity is too small. */
int64_t orb_fs_read_into(const char *path, size_t path_len, void *out, size_t capacity);

/* Create or replace a file. path is the UTF-8 path, path_len is its byte count;
 * data must be readable for len bytes (NULL is allowed when len is zero).
 * Returns ORB_FS_OK or a positive orb_fs_status. A zero-length write creates
 * or empties the file as usual. This does not promise a physical-disk flush. */
int orb_fs_write(const char *path, size_t path_len, const void *data, size_t len);

/* Whole-file convenience adapters with the same input/buffer contracts as
 * the raw functions above. They return a byte count or zero on success,
 * respectively, and -1 with errno set on failure. Success leaves errno
 * untouched. These are not file descriptors or POSIX read/write. */
int64_t orb_read_file(const char *path, size_t path_len, void *out, size_t capacity);
int orb_write_file(const char *path, size_t path_len, const void *data, size_t len);

/* Returns nonzero only for the versioned ring-3 read-descriptor ABI. */
int orb_fd_available(void);

/* Open a UTF-8 path to an existing regular file, at most 4096 bytes.
 * Returns a positive opaque token at offset 0 or a negative orb_fs_status.
 * Tokens are limited to the originating process and may not be transferred. */
int64_t orb_fd_open_read(const char *path, size_t path_len);
/* Open an existing regular file for sequential writing at offset zero. */
int64_t orb_fd_open_write(const char *path, size_t path_len);
/* Open an existing regular file for reading and writing at offset zero. */
int64_t orb_fd_open_rw(const char *path, size_t path_len);
/* Duplicate a live read/write token. The duplicate shares the open file
 * description (cursor and access mode) with the original. `minimum` is a
 * lower bound on the returned token, matching F_DUPFD. Returns a positive
 * token or a negative orb_fs_status. */
int64_t orb_fd_dup(uint64_t token, uint64_t minimum);

/* Read up to capacity (at most 64 KiB) into a writable output buffer.
 * Returns a byte count, zero at EOF, or a negative orb_fs_status.
 * A NULL buffer with zero capacity is allowed and does not advance the offset.
 * Failed reads do not advance it either. The caller owns the buffer. */
int64_t orb_fd_read(uint64_t token, void *out, size_t capacity);

/* Move an owned read token by a signed byte delta. Origin 0 is start,
 * 1 is the descriptor cursor, 2 is EOF. Returns the absolute offset or
 * a negative orb_fs_status. Failure preserves cursor; errno is untouched.
 * A kernel without the seek capability returns -ORB_FS_UNSUPPORTED. */
int64_t orb_fd_seek(uint64_t token, int64_t offset, unsigned origin);

/* Returns zero after closing an owned token, or a negative orb_fs_status.
 * Calling after close fails. All remaining tokens are closed on process exit.
 * These functions do not change errno or claim POSIX compatibility. */
int orb_fd_close(uint64_t token);

/* Test the separate write descriptor capability; it is off on Live USB.
 * Create accepts a 1..4096 byte UTF-8 path, replaces an existing regular
 * file with an empty one or creates it under an existing directory. */
int orb_fd_write_available(void);
int64_t orb_fd_create(const char *path, size_t len);
/* Exclusive creation. Existing entries, including symlinks, are preserved. */
int64_t orb_fd_create_new(const char *path, size_t len);
/* Internal write-token adapters used by open(2). */
int64_t orb_std_fd_create(const void *path, size_t len);
int64_t orb_std_fd_append(const void *path, size_t len);
/* Write up to 64 KiB at the sequential cursor. Returns committed bytes
 * or a negative orb_fs_status. Close with orb_fd_close. Not POSIX and
 * does not imply a durable disk flush. */
int64_t orb_fd_write(uint64_t token, const void *data, size_t len);

/* Separate append-create/position contract, absent on old kernels and Live USB.
 * Open a regular UTF-8 path, creating it under an existing directory if absent.
 * Never truncate. Writes use the current EOF each call; close with orb_fd_close. */
int orb_fd_append_create_available(void);
int64_t orb_fd_append_create(const char *path, size_t len);
/* Return the stored absolute cursor of a writable token or a negative status.
 * Opening an append token starts at EOF; another token cannot move this cursor.
 * Does not seek or change errno. */
int64_t orb_fd_write_position(uint64_t token);

/* Application entry implemented by the caller. The returned code is
 * passed to Orbita's EXIT syscall by the SDK runtime. */
int orb_app_main(void);

/* Internal adapters used by the native Rust standard library platform layer.
 * They follow the syscall contracts in orbita-abi and are not POSIX. */
int64_t orb_std_list(const void *path, size_t len, void *out, size_t capacity);
int orb_std_delete(const void *path, size_t len);
/* Wall-clock seconds since 1970-01-01 UTC from the CMOS RTC (one-second
 * resolution). Returns 0 when the kernel reports invalid RTC fields or does
 * not implement the operation, so callers see the Unix epoch, never a
 * wrapped negative status. */
uint64_t orb_std_unix_time(void);

/* Path metadata without opening a file. kind is 0 for a regular file, 1 for
 * a directory, or 2 for a symbolic link (FS_LSTAT); size is the file length
 * in bytes (zero for a directory, the stored target length for a symlink);
 * mode holds the permission bits. Returns zero, a negative orb_fs_status, or
 * -ORB_FS_UNSUPPORTED on a kernel without the operation. */
struct orb_stat {
    uint64_t size;
    uint32_t kind;
    uint32_t mode;
    uint32_t uid;
    uint32_t gid;
};
/* Follows a final symbolic link. */
int64_t orb_std_stat(const void *path, size_t len, struct orb_stat *out);
/* As orb_std_stat, but does not follow a final symbolic link: a symlink is
 * reported with kind == 2 and size equal to its target length. Returns -ORB_FS_UNSUPPORTED
 * on an older kernel without FS_LSTAT. */
int64_t orb_std_lstat(const void *path, size_t len, struct orb_stat *out);
/* Store owner/group ids. u32::MAX leaves that field unchanged. The VFS
 * records ownership but does not enforce it. Returns zero or a negative
 * orb_fs_status. */
int64_t orb_std_chown(const void *path, size_t len, uint32_t owner, uint32_t group);
/* As orb_std_chown, but does not follow a final symbolic link: the owner/group
 * of the link itself are changed. Returns zero or a negative orb_fs_status
 * (-ORB_FS_UNSUPPORTED on an older kernel). */
int64_t orb_std_lchown(const void *path, size_t len, uint32_t owner, uint32_t group);
int64_t orb_fd_chown(uint64_t token, uint32_t owner, uint32_t group);
/* Change permission bits (masked to 0o7777). Returns zero or a negative
 * orb_fs_status. */
int64_t orb_std_chmod(const void *path, size_t len, uint32_t mode);
/* Advisory path lock: 0 unlock, 1 exclusive try, 2 shared try. Returns zero
 * or a negative orb_fs_status (-ORB_FS_BUSY when held). */
int64_t orb_std_lock(const void *path, size_t len, uint32_t operation);
/* Create a directory and missing parents. Returns zero or a negative
 * orb_fs_status (-ORB_FS_UNSUPPORTED on an older kernel). */
int64_t orb_std_mkdir(const void *path, size_t len);
/* Rename to a vacant destination. Both paths are UTF-8
 * pointer/length pairs; returns zero or a negative orb_fs_status. */
int64_t orb_std_rename(const void *old_path, size_t old_len,
                       const void *new_path, size_t new_len);
int64_t orb_std_link(const void *old_path, size_t old_len,
                     const void *new_path, size_t new_len);
/* Symbolic links. The target need not exist. readlink writes at most
 * capacity bytes and returns the stored target length; a null buffer with
 * zero capacity only probes it. */
int64_t orb_std_symlink(const void *target, size_t target_len,
                        const void *link, size_t link_len);
int64_t orb_std_readlink(const void *path, size_t len, void *out, size_t capacity);
/* Resize or flush a regular file. Returns zero or a negative status. */
int64_t orb_std_truncate(const void *path, size_t len, uint64_t size);
int64_t orb_std_fsync(const void *path, size_t len);
int64_t orb_fd_truncate(uint64_t token, uint64_t size);
int64_t orb_fd_fsync(uint64_t token);
/* Descriptor metadata and permissions, without following a path. */
int64_t orb_fd_stat(uint64_t token, struct orb_stat *out);
int64_t orb_fd_chmod(uint64_t token, uint32_t mode);

/* Socket descriptors live in a distinct high range so poll/close can tell
 * them apart from regular-file tokens. The low bits hold the kernel id; the
 * UDP bit selects the UDP table instead of the TCP table. */
#define ORB_SOCKET_FD_BASE 0x40000000u
#define ORB_SOCKET_FD_UDP 0x20000000u
#define ORB_SOCKET_FD_ID_MASK 0x1fffffffu
/* Logical fds created by the POSIX socket(2) facade. They map to a kernel
 * token after bind/connect/listen and are resolved by orb_socket_fd_info. */
#define ORB_POSIX_SOCKET_FD_BASE 0x50000000u
#define ORB_POSIX_SOCKET_SLOTS 16
int orb_socket_is_fd(uint64_t token);
/* Resolve a socket-shaped fd. Returns 0 for a non-socket, 1 for a configured
 * kernel token, 2 for a created-but-unconfigured POSIX socket, 3 for a stale
 * logical fd. Fills token (kernel token) and udp (nonzero for datagrams). */
int orb_socket_fd_info(uint64_t fd, uint64_t *token, int *udp);
/* Close a configured or unconfigured POSIX socket fd or a direct token. */
int orb_posix_socket_close_fd(int fd);
/* Nonzero when fcntl(F_SETFL) marked this descriptor O_NONBLOCK. */
int orb_posix_nonblocking(uint64_t token);

/* IPv6 POSIX socket facade. Logical fds live below the kernel token range. */
#define ORB_SOCKET6_FD_BASE 0x51000000u
#define ORB_SOCKET6_SLOTS 16
int orb_socket6_is_fd(int fd);
int64_t orb_socket6_tcp_connect(const void *local, const void *peer, uint32_t ttl);
int64_t orb_socket6_tcp_listen(const void *local);
int64_t orb_socket6_local_id(uint64_t id, void *out);
int64_t orb_socket6_peer_id(uint64_t id, void *out);
int64_t orb_socket6_accept_id(uint64_t id);
int64_t orb_socket6_shutdown_id(uint64_t id, uint32_t directions);
int64_t orb_socket6_send_id(uint64_t id, const void *data, size_t length);
int64_t orb_socket6_read_id(uint64_t id, void *data, size_t length, uint32_t peek);
int64_t orb_socket6_poll_id(uint64_t id);
int64_t orb_socket6_close_id(uint64_t id);
int64_t orb_socket6_udp_bind(const void *local);
int64_t orb_socket6_udp_connect(uint64_t id, const void *peer);
int64_t orb_socket6_sendto_id(uint64_t id, const void *data, size_t length,
                              const void *destination);
int64_t orb_socket6_recv_id(uint64_t id, void *data, size_t length,
                            void *source);
int64_t orb_socket6_peek_id(uint64_t id, void *data, size_t length,
                            void *source);
int64_t orb_socket6_udp_poll_id(uint64_t id);
int64_t orb_socket6_udp_close_id(uint64_t id);
int64_t orb_socket6_poll(int fd);
int64_t orb_acl_get(const char *path, void *buffer, size_t capacity);
int64_t orb_acl_set(const char *path, const void *entries, size_t count);
int64_t orb_acl_get_default(const char *path, void *buffer, size_t capacity);
int64_t orb_acl_set_default(const char *path, const void *entries, size_t count);
int64_t orb_cap_get(const char *path, uint64_t *bits);
int64_t orb_cap_set(const char *path, uint64_t bits);
int64_t orb_cap_get_proc(uint64_t *bits);
int64_t orb_cap_set_proc(uint64_t bits);

/* Full capability sets. effective for a file is presented as the permitted
 * mask when the file effective bit is set. */
struct orb_cap_sets {
    uint64_t permitted;
    uint64_t effective;
    uint64_t inheritable;
};
int64_t orb_cap_get_sets(const char *path, struct orb_cap_sets *sets);
int64_t orb_cap_set_sets(const char *path, const struct orb_cap_sets *sets);
int64_t orb_cap_get_proc_sets(struct orb_cap_sets *sets);
int64_t orb_cap_set_proc_sets(const struct orb_cap_sets *sets);
int64_t orb_cap_get_bounding(uint64_t *bits);
int64_t orb_cap_drop_bounding(int capability);
int64_t orb_cap_get_ambient(uint64_t *bits);
int64_t orb_cap_ambient_raise(int capability);
int64_t orb_cap_ambient_lower(int capability);
int64_t orb_cap_ambient_clear(void);

/* DNS records: A and AAAA answers as [family, length, address] pairs; PTR
 * answers return a raw name. Negative results use orb_fs_status. */
int64_t orb_dns_resolve_host(const char *name, size_t length, void *out,
                             size_t capacity);
int64_t orb_dns_resolve_ptr(uint32_t address, void *out, size_t capacity);
/* IPv6 PTR lookup: address is 16 network-order bytes. */
int64_t orb_dns_resolve_ptr6(const void *address, void *out, size_t capacity);

/* Pipes: ids are kernel slots; POSIX descriptors encode the id plus a write
 * bit. Reads/writes may return -ORB_FS_BUSY when the peer side would block. */
#define ORB_PIPE_FD_BASE 0x30000000u
#define ORB_PIPE_FD_WRITE 0x08000000u
#define ORB_PIPE_FD_ID_MASK 0x00ffffffu
int64_t orb_pipe_create(void);
int64_t orb_pipe_read(uint32_t id, void *out, size_t capacity);
int64_t orb_pipe_write(uint32_t id, const void *data, size_t length);
int64_t orb_pipe_close(uint32_t id, int write_end);
int64_t orb_pipe_status(uint32_t id);
/* Wait options: WNOHANG=1, WUNTRACED=2, WCONTINUED=8. Output is a POSIX wait
 * status. Returns the pid, 0 with WNOHANG, or a negative status. */
int64_t orb_process_wait(int32_t pid, int options, uint32_t *status);
/* Stage-2 enabler: clone the caller's user PML4 and app region into private
 * persistent frames, verify byte equality and release the frames. Returns 1
 * on success, 0 when paging is unavailable or verification failed. */
int64_t orb_process_clone_selftest(void);
/* Fork the calling process (copy-on-write): returns the child pid in
 * the parent and 0 in the child, or a negative orb_fs_status. */
int64_t orb_process_fork(void);
/* Replace the current process image (execve): path ptr/len + launch packet
 * ptr/len (PROCESS_SPAWN_EX format). Returns 0 on entry handoff or a negated
 * orb_fs_status if the image could not be loaded. */
int64_t orb_process_exec(const void *path, size_t path_len,
                         const void *packet, size_t packet_len);
int64_t orb_ipv6_link_local(void *address);
int64_t orb_ipv6_global(void *address);
int64_t orb_ipv6_router_solicit(void);
int64_t orb_process_credentials(uint32_t out[6]);
int64_t orb_process_setresuid(uint32_t real, uint32_t effective, uint32_t saved);
int64_t orb_process_setresgid(uint32_t real, uint32_t effective, uint32_t saved);
int64_t orb_cpu_count(void);
int64_t orb_socket6_join_multicast(uint64_t id, const void *group);
int64_t orb_socket6_leave_multicast(uint64_t id, const void *group);
int64_t orb_socket6_read(int fd, void *buffer, size_t count, uint32_t peek);
int64_t orb_socket6_write(int fd, const void *buffer, size_t count);
int orb_socket6_close(int fd);
/* Readiness bits for a socket descriptor: 1 readable, 2 writable,
 * 4 hangup, 8 urgent; negative for an unknown or closed socket. */
int64_t orb_socket_poll(uint64_t token);
/* Park the calling C thread until network activity or an absolute deadline (ms). */
int64_t orb_park_network(uint64_t deadline);
/* Close a socket descriptor, returning zero or a negative orb_fs_status. */
int orb_socket_close_fd(uint64_t token);

/* TCP client transport for the Rust std net PAL: IPv4 address as a host-order
 * u32, port, and a session-local socket token. Returns a token or a negative
 * status; send/recv return a byte count or a negative status. */
int64_t orb_socket_connect(uint32_t address, uint16_t port);
int64_t orb_socket_send(uint64_t token, const void *data, size_t length);
int64_t orb_socket_recv(uint64_t token, void *data, size_t length);
int64_t orb_socket_close(uint64_t token);
/* Shut down read (1), write (2) or both directions (3). */
int64_t orb_socket_shutdown(uint64_t token, uint32_t directions);
/* Set TTL before the TCP handshake or access TTL on an existing endpoint. */
int64_t orb_socket_connect_ttl(uint32_t address, uint16_t port, uint32_t ttl);
int64_t orb_socket_ttl(uint64_t token, uint32_t ttl);
/* Set idle seconds (0 disables), probe interval in seconds and probe count. */
int64_t orb_socket_keepalive(uint64_t token, uint32_t idle, uint32_t interval, uint32_t count);
/* TCP control operations: NODELAY, receive window, abort, pending close. */
enum { ORB_TCP_NODELAY = 1, ORB_TCP_RCVBUF, ORB_TCP_ABORT, ORB_TCP_PENDING };
int64_t orb_socket_control(uint64_t token, uint32_t operation, uint32_t value);
/* Bound TCP bytes awaiting acknowledgment. */
int64_t orb_socket_sndbuf(uint64_t token, uint32_t length);
/* Mark the final byte as urgent. */
int64_t orb_socket_send_urgent(uint64_t token, const void *data, size_t length);
int64_t orb_socket_set_inline(uint64_t token, uint32_t enabled);
/* Nonempty buffer: 0 EOF, -ORB_FS_BUSY pending, positive count on success.
 * Modes 0 consume, 1 peek, 2 peek-all, 3/4 urgent consume/peek, 5 snapshot. */
int64_t orb_socket_read(uint64_t token, void *data, size_t length, uint32_t peek);
/* Six bytes: local IPv4 address followed by the big-endian port. */
int64_t orb_socket_local(uint64_t token, void *address, size_t capacity);
int64_t orb_socket_state(uint64_t token);
/* Listener/client helpers: address is IPv4 in host order, zero means the
 * first Ethernet address. listen returns an id or a negative status; accept
 * returns a socket id, zero when none is pending, or a negative status.
 * peer writes 6 bytes (IPv4 then big-endian port) and returns 6. */
int64_t orb_socket_listen(uint32_t address, uint16_t port);
int64_t orb_socket_accept(uint64_t listener);
int64_t orb_socket_peer(uint64_t token, void *address, size_t capacity);
/* UDP: bind returns an id or negative status; send takes a 6-byte destination
 * and returns the sent length; recv returns the length, UINT64_MAX when
 * nothing is queued, and optionally writes the 6-byte source; close frees it. */
int64_t orb_socket_udp_bind(uint32_t address, uint16_t port);
/* Restrict incoming datagrams to a peer, including queued packets. */
int64_t orb_socket_udp_connect(uint64_t token, uint32_t address, uint16_t port);
int64_t orb_socket_udp_send(uint64_t token, const void *data, size_t length,
                            const void *destination);
/* A null destination sends to the peer selected by udp_connect; this is the
 * path POSIX write(2) uses for a connected datagram socket. */
int64_t orb_socket_udp_recv(uint64_t token, void *data, size_t length, void *source);
/* Like recv, without removing the datagram. */
int64_t orb_socket_udp_peek(uint64_t token, void *data, size_t length, void *source);
int64_t orb_socket_udp_close(uint64_t token);
/* Resolve an IPv4 name (numeric or DNS through the gateway). Returns the
 * address as a host-order 32-bit value or a negative status. */
int64_t orb_socket_resolve(const char *name, size_t length);
/* Same with an explicit DNS server address (host order IPv4) and port;
 * zero keeps the gateway and port 53. */
int64_t orb_socket_resolve_at(const char *name, size_t length,
                              uint32_t address, uint16_t port);
/* Copies up to length queued bytes without consuming them; returns the count. */
int64_t orb_socket_peek(uint64_t token, void *data, size_t length);
/* IPv4 TTL get/set for TCP sockets and UDP endpoints. Set returns zero or a
 * negative status; get returns the TTL (0 when the id is unknown). */
int64_t orb_socket_set_ttl(uint64_t token, uint32_t ttl);
int64_t orb_socket_get_ttl(uint64_t token);
int64_t orb_socket_udp_set_ttl(uint64_t token, uint32_t ttl);
int64_t orb_socket_udp_get_ttl(uint64_t token);
/* Multicast group membership and local delivery for UDP endpoints. The
 * interface address may be zero for any. Returns zero or a negative status;
 * get returns 0/1. */
int64_t orb_socket_join_multicast(uint64_t token, uint32_t group, uint32_t interface_address);
int64_t orb_socket_leave_multicast(uint64_t token, uint32_t group, uint32_t interface_address);
int64_t orb_socket_set_multicast_loop(uint64_t token, uint32_t enabled);
int64_t orb_socket_get_multicast_loop(uint64_t token);
/* Console input: drains pending PS/2 keys into buffer (ASCII, Enter is \n,
 * backspace is 0x08) and returns the byte count, zero when pending, -9 on EOF. */
int64_t orb_stdin_read(void *buffer, size_t capacity);
/* Pending console byte count without consuming input. */
int64_t orb_stdin_pending(void);

/* Packed process startup data. section 0 is argv, 1 is the environment;
 * both are NUL-terminated UTF-8 strings. Section 2 is the raw UTF-8 cwd. With a null buffer and zero capacity
 * it returns the byte length. Otherwise it copies into capacity bytes and
 * returns the length, or UINT64_MAX when the buffer is too small or the
 * kernel has no startup data. */
uint64_t orb_process_start(uint64_t section, void *buffer, uint64_t capacity);

/* Run a child package synchronously. path/path_len name an entry in the guest
 * volume; arguments is packed NUL-terminated argv (argv[0] first) or NULL.
 * Returns the child exit code (>= 0) or a negative orb_fs_status. The parent
 * keeps its files, heap and arguments across the call. */
int64_t orb_process_spawn(const void *path, size_t path_len,
                          const void *arguments, size_t arguments_len);

/* Current native launch ID. */
uint32_t orb_process_id(void);
/* Effective identity of the current launch. */
uint32_t orb_process_uid(void);
uint32_t orb_process_gid(void);
/* Replace the effective identity. Only root may change it. Returns zero or
 * a negative orb_fs_status. */
int64_t orb_process_set_identity(uint32_t uid, uint32_t gid);
/* Packet: two little-endian uint32 lengths for argv and env, then four bytes
 * (stdout and stderr: 0 inherit, 1 capture, 2 discard; stdin: 1 EOF; reserved 0).
 * Append packed argv and env, then the absolute cwd without a terminal NUL.
 * Returns pid in bits 32..62 and exit code in bits 0..31, or a negative status. */
int64_t orb_process_spawn_ex(const void *path, size_t path_len,
                             const void *packet, size_t size);

/* Captured output of the most recent spawned child. section 0 is stdout,
 * 1 is stderr. With a null buffer
 * and zero capacity it returns the byte length; otherwise it copies into
 * capacity bytes and returns the length, or UINT64_MAX. */
uint64_t orb_process_child_output(uint64_t section, void *buffer, uint64_t capacity);

#ifdef __cplusplus
}
#endif

#endif
