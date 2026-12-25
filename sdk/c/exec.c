/* POSIX execve over the Orbita PROCESS_EXEC ABI. */
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "orbita.h"

#define ORB_EXEC_SECTION_MAX 32768u
#define ORB_EXEC_LAUNCH_MAX (12u + 2u * ORB_EXEC_SECTION_MAX + 4096u)

static size_t pack_strings(unsigned char *out, char *const list[]) {
    size_t len = 0;
    for (size_t i = 0; list[i] != NULL; ++i) {
        const size_t n = strlen(list[i]) + 1;
        memcpy(out + len, list[i], n);
        len += n;
    }
    return len;
}

static void store_le32(unsigned char *dst, size_t value) {
    dst[0] = (unsigned char)(value & 0xff);
    dst[1] = (unsigned char)((value >> 8) & 0xff);
    dst[2] = (unsigned char)((value >> 16) & 0xff);
    dst[3] = (unsigned char)((value >> 24) & 0xff);
}

int execve(const char *path, char *const argv[], char *const envp[]) {
    if (path == NULL || path[0] == '\0') {
        errno = EINVAL;
        return -1;
    }
    char cwd[1024];
    if (getcwd(cwd, sizeof cwd) == NULL) {
        cwd[0] = '/';
        cwd[1] = '\0';
    }
    const size_t path_len = strlen(path);
    size_t argv_len = 0;
    size_t env_len = 0;
    if (argv != NULL) {
        for (size_t i = 0; argv[i] != NULL; ++i) argv_len += strlen(argv[i]) + 1;
    }
    if (argv_len == 0) argv_len = path_len + 1;
    if (envp != NULL) {
        for (size_t i = 0; envp[i] != NULL; ++i) env_len += strlen(envp[i]) + 1;
    }
    const size_t cwd_len = strlen(cwd);
    const size_t total = 12 + argv_len + env_len + cwd_len;
    if (argv_len > ORB_EXEC_SECTION_MAX || env_len > ORB_EXEC_SECTION_MAX
        || total > ORB_EXEC_LAUNCH_MAX) {
        errno = E2BIG;
        return -1;
    }
    unsigned char *packet = malloc(total);
    if (packet == NULL) {
        errno = ENOMEM;
        return -1;
    }
    store_le32(packet, argv_len);
    store_le32(packet + 4, env_len);
    packet[8] = 0;   /* stdout: inherit */
    packet[9] = 0;   /* stderr: inherit */
    packet[10] = 0;  /* stdin open */
    packet[11] = 0;
    size_t at = 12;
    if (argv != NULL && argv[0] != NULL) {
        at += pack_strings(packet + at, argv);
    } else {
        memcpy(packet + at, path, path_len + 1);
        at += path_len + 1;
    }
    if (envp != NULL) at += pack_strings(packet + at, envp);
    memcpy(packet + at, cwd, cwd_len);
    at += cwd_len;
    const int64_t result = orb_process_exec(path, path_len, packet, at);
    errno = result == -ORB_FS_NOT_FOUND ? ENOENT : EINVAL;
    free(packet);
    return -1;
}
