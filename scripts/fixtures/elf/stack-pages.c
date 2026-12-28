/* Test private stack pages on x86-64. Keep the far probes in a real
 * automatic object, with no stack-clash probe loop inserted beforehand.
 * x86_64-linux-gnu-gcc -std=c17 -O2 -Wall -Wextra -Werror -fPIE -pie \
 *   -fno-stack-clash-protection -Wl,-z,now scripts/fixtures/elf/stack-pages.c \
 *   -o target/orb-stack
 * orbita-build import-linux "$ROOT" target/orb-stack target/orb-stack.orbimg
 * orbita-build verify target/orb-stack.orbimg
 * Place /pkg/orb-stack.orbimg on the command disk. On separate boots run
 * qemu-linux-commands.py --cases stack-eager, then --cases stack-cold
 * with test-demand-stack. Linux --reference has a distinct output.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

enum { PAGE = 4096, PAGES = 1024 };

static int resident(volatile unsigned char *p, int expected) {
    unsigned char state = 0xff;
    return mincore((void *)(uintptr_t)p, PAGE, &state) == 0 && (state & 1) == expected;
}

/* Test a real CPU read from the initial, untouched page, independent of
 * the compiler's assumptions about uninitialized automatic objects. */
static unsigned char peek(const volatile unsigned char *p) {
    unsigned char result;
    __asm__ volatile("movb (%1), %0" : "=q"(result) : "r"(p) : "memory");
    return result;
}

__attribute__((noinline)) static int exercise(int initial) {
    _Alignas(PAGE) volatile unsigned char frame[PAGES * PAGE];
    volatile unsigned char *load = frame + 128 * PAGE;
    volatile unsigned char *store = frame + 384 * PAGE;
    volatile unsigned char *untouched = frame + 640 * PAGE;
    volatile unsigned char *rights = frame + 896 * PAGE;
    /* The first function call can touch the low edge. The probes are at
     * least 512 KiB away from either edge and 1 MiB apart. */
    if (!resident(load, initial) || !resident(store, initial) ||
        !resident(untouched, initial) || !resident(rights, initial)) return 2;
    if (peek(load + 13) || !resident(load, 1) || !resident(store, initial)) return 3;
    store[41] = 0x5a;
    if (!resident(store, 1) || store[41] != 0x5a || peek(store + 42)) return 4;

    pid_t child = fork();
    if (child < 0) return 5;
    if (!child) {
        if (store[41] != 0x5a || !resident(untouched, initial)) _exit(21);
        store[41] = 0x39;
        untouched[0] = 0x7b;
        if (!resident(untouched, 1) || untouched[0] != 0x7b || store[41] != 0x39) _exit(22);
        _exit(0);
    }
    int status;
    pid_t done;
    do {
        done = waitpid(child, &status, 0);
    } while (done < 0 && errno == EINTR);
    if (done != child || !WIFEXITED(status)) return 6;
    if (WEXITSTATUS(status)) return WEXITSTATUS(status);
    if (store[41] != 0x5a || !resident(untouched, initial) || peek(untouched)) return 7;

    if (!resident(rights, initial)) return 8;
    void *page = (void *)(uintptr_t)rights;
    if (mprotect(page, PAGE, PROT_NONE) || mprotect(page, PAGE, PROT_READ)) return 9;
    if (peek(rights + 73) || mprotect(page, PAGE, PROT_READ | PROT_WRITE)) return 10;
    rights[73] = 0x14;
    return rights[73] == 0x14 && resident(rights, 1) ? 0 : 11;
}

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    int eager = !strcmp(argv[1], "eager");
    int reference = !strcmp(argv[1], "--reference");
    if (!eager && !reference && strcmp(argv[1], "cold")) return 1;
    int result = exercise(eager);
    if (result) return result;
    const char *message = reference ? "host stack reference only\n" :
        eager ? "stack eager, zero read, direct write, private fork, protection restored\n" :
                "stack cold, zero read, direct write, private fork, protection restored\n";
    size_t n = strlen(message);
    return write(STDOUT_FILENO, message, n) == (ssize_t)n ? 0 : 12;
}
