/* Offline x86-64 glibc probe. Only touches its own anonymous pages.
 *
 * x86_64-linux-gnu-gcc -std=c17 -O2 -Wall -Wextra -Werror -fPIE -pie \
 *   -Wl,-z,now scripts/fixtures/elf/advice.c -o target/orb-advice
 * orbita-build import-linux "$ROOT" target/orb-advice target/orb-advice.orbimg
 * orbita-build verify target/orb-advice.orbimg
 *
 * Place the image at /pkg/orb-advice.orbimg and run the ordinary
 * scripts/qemu-linux-commands.py fixture with --cases advice.
 * A Linux host may support PKRU or lack the syscall. The optional
 * --reference run skips only that probe and prints a distinct result
 * that the guest verifier will never accept.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <limits.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

enum { PAGE = 4096, SPAN = 3 * PAGE };
enum { RW = PROT_READ | PROT_WRITE, PRIVATE = MAP_PRIVATE | MAP_ANONYMOUS };

enum inheritance { OMIT, COPY, WIPE };

static int child(unsigned char *p, enum inheritance policy) {
    unsigned char resident;
    unsigned char *middle = p + PAGE;
    if (p[0] != 11 || p[SPAN - 1] != 33) return 31;
    int result = mincore(middle, PAGE, &resident);
    if (policy == COPY) {
        if (result != 0 || middle[0] != 22 || middle[PAGE - 1] != 44) return 32;
    } else if (policy == WIPE) {
        if (result != 0) return 37;
        for (size_t i = 0; i < PAGE; i++)
            if (middle[i]) return 38;
    } else {
        /* Do not dereference a missing page. Reuse only a proven hole,
         * without replacing any mapping. */
        if (result != -1 || errno != ENOMEM) return 33;
        if (mmap(middle, PAGE, RW, PRIVATE | MAP_FIXED_NOREPLACE, -1, 0) != middle)
            return 34;
        if (middle[0] || middle[PAGE - 1]) return 35;
    }
    volatile unsigned char *copy = middle;
    copy[0] = 77;
    copy[PAGE - 1] = 88;
    return (copy[0] != 77 || copy[PAGE - 1] != 88) ? 36 : 0;
}

static int check_fork(unsigned char *p, enum inheritance policy) {
    pid_t id = fork();
    if (id < 0) return 21;
    if (!id) _exit(child(p, policy));
    int status;
    pid_t done;
    do {
        done = waitpid(id, &status, 0);
    } while (done < 0 && errno == EINTR);
    if (done != id || !WIFEXITED(status)) return 22;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    return (p[0] != 11 || p[PAGE] != 22 || p[2 * PAGE - 1] != 44 || p[SPAN - 1] != 33)
        ? 23 : 0;
}

int main(int argc, char **argv) {
    int reference = argc == 2 && !strcmp(argv[1], "--reference");
    if (argc != 1 && !reference) return 1;
    unsigned char *p = mmap(NULL, SPAN, RW, PRIVATE, -1, 0);
    if (p == MAP_FAILED) return 2;
    p[0] = 11;
    p[PAGE] = 22;
    p[2 * PAGE - 1] = 44;
    p[SPAN - 1] = 33;
    if (madvise(p, SPAN, INT_MAX) != -1 || errno != EINVAL) return 3;
    if (madvise(p + 1, PAGE, MADV_DONTFORK) != -1 || errno != EINVAL) return 4;
    if (madvise(p + PAGE, 1, MADV_DONTFORK) || mprotect(p + PAGE, PAGE, PROT_READ)) return 5;
    if (madvise(p, SPAN, MADV_POPULATE_READ)) return 6;
    if (madvise(p, SPAN, MADV_POPULATE_WRITE) != -1 || errno != EINVAL) return 7;
    int result = check_fork(p, OMIT);
    if (result) return result;
    if (mprotect(p + PAGE, PAGE, RW) || madvise(p + PAGE, PAGE, MADV_DOFORK)) return 8;
    if (madvise(p, SPAN, MADV_POPULATE_WRITE)) return 9;
    result = check_fork(p, COPY);
    if (result) return result;
    memset(p + PAGE + 1, 0x5a, PAGE - 2);
    if (madvise(p + PAGE, 1, MADV_WIPEONFORK)) return 16;
    result = check_fork(p, WIPE);
    if (result) return result;
    for (size_t i = PAGE + 1; i < 2 * PAGE - 1; i++)
        if (p[i] != 0x5a) return 17;
    if (madvise(p + PAGE, PAGE, MADV_KEEPONFORK)) return 18;
    result = check_fork(p, COPY);
    if (result) return result;
    if (munmap(p, SPAN)) return 10;
    if (reference) {
        static const char host[] = "host advice only, no pkey check\n";
        return write(STDOUT_FILENO, host, sizeof host - 1) == (ssize_t)sizeof host - 1 ? 0 : 11;
    }
    if (syscall(SYS_pkey_alloc, 1UL, 0UL) != -1 || errno != EINVAL) return 12;
    if (syscall(SYS_pkey_alloc, 0UL, 4UL) != -1 || errno != EINVAL) return 13;
    if (syscall(SYS_pkey_alloc, 0UL, 0UL) != -1 || errno != ENOSPC) return 14;
    static const char ok[] = "DONTFORK hole reused, DOFORK private, parent intact\n"
                             "WIPEONFORK zeroed, KEEPONFORK copied\n"
                             "POPULATE rights checked, pkey_alloc ENOSPC\n";
    return write(STDOUT_FILENO, ok, sizeof ok - 1) == (ssize_t)sizeof ok - 1 ? 0 : 15;
}
