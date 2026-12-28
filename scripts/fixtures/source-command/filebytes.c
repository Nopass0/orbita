/* Static Linux file inspector. libc supplies the complete startup code,
 * directory API, TLS setup and system call wrappers. No Orbita headers. */
#define _GNU_SOURCE
#include <asm/prctl.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <unistd.h>

#define COOKIE UINT64_C(0x751ed6fcd19c350a)
static _Thread_local volatile uint64_t cookie = COOKIE;
static _Thread_local unsigned char block[4096];

static int check_runtime(void)
{
    unsigned long fs = 0;
    struct rlimit stack;
    const volatile unsigned char *fresh = block;
    if (syscall(SYS_arch_prctl, ARCH_GET_FS, &fs) || !fs ||
            fs != (uintptr_t)__builtin_thread_pointer() || cookie != COOKIE)
        return 3;
    for (size_t i = 0; i < sizeof(block); ++i)
        if (fresh[i] != 0)
            return 4;
    cookie = COOKIE + 1;
    if (getrlimit(RLIMIT_STACK, &stack) || stack.rlim_cur < 65536 ||
            stack.rlim_cur > stack.rlim_max)
        return 5;
    return 0;
}

int main(int argc, char **argv)
{
    if (argc != 2 || !*argv[1] || strchr(argv[1], '/') ||
            !strcmp(argv[1], ".") || !strcmp(argv[1], ".."))
        return 2;
    int status = check_runtime();
    if (status)
        return status;
    DIR *directory = opendir(".");
    if (!directory)
        return 6;
    unsigned seen = 0;
    errno = 0;
    struct dirent *entry;
    while ((entry = readdir(directory)))
        seen += strcmp(entry->d_name, argv[1]) == 0;
    if (errno || seen != 1) {
        closedir(directory);
        return 7;
    }
    int fd = openat(dirfd(directory), argv[1], O_RDONLY | O_NOFOLLOW);
    if (closedir(directory) || fd < 0)
        return 8;
    size_t count = 0;
    uint64_t sum = 0;
    ssize_t n;
    while ((n = read(fd, block, sizeof(block))) > 0) {
        count += (size_t)n;
        for (ssize_t i = 0; i < n; ++i)
            sum += block[i];
    }
    if (n || close(fd))
        return 9;
    if (cookie != COOKIE + 1)
        return 10;
    char output[512];
    int len = snprintf(output, sizeof(output), "%s %zu %llu\n", argv[1],
                       count, (unsigned long long)sum);
    if (len < 0 || (size_t)len >= sizeof(output))
        return 11;
    return write(STDOUT_FILENO, output, (size_t)len) == len ? 0 : 12;
}
