/* x86-64 glibc probe using only private anonymous mappings.
 * x86_64-linux-gnu-gcc -std=c17 -O2 -Wall -Wextra -Werror -fPIE -pie \
 *   -Wl,-z,now scripts/fixtures/elf/mremap.c -o target/orb-move
 * orbita-build import-linux "$ROOT" target/orb-move target/orb-move.orbimg
 * orbita-build verify target/orb-move.orbimg
 * Install /pkg/orb-move.orbimg, then run qemu-linux-commands.py --cases mremap.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

enum { PAGE = 4096, RW = PROT_READ | PROT_WRITE, PRIVATE = MAP_PRIVATE | MAP_ANONYMOUS };

static int filled(const volatile unsigned char *p, int n, unsigned char byte) {
    for (int i = 0; i < n; ++i)
        if (p[i] != byte) return 0;
    return 1;
}

int main(void) {
    /* The two middle pages cannot grow over the right neighbour. */
    unsigned char *p = mmap(NULL, 4 * PAGE, RW, PRIVATE, -1, 0);
    if (p == MAP_FAILED) return 1;
    unsigned char *old = p + PAGE;
    unsigned char *right = p + 3 * PAGE;
    memset(p, 11, PAGE);
    memset(old, 22, PAGE);
    memset(old + PAGE, 33, PAGE);
    memset(right, 44, PAGE);
    if (mremap(old, 2 * PAGE, 3 * PAGE, 0) != MAP_FAILED || errno != ENOMEM) return 2;
    if (!filled(old, PAGE, 22) || !filled(old + PAGE, PAGE, 33)) return 3;
    unsigned char *q = mremap(old, 2 * PAGE, 3 * PAGE, MREMAP_MAYMOVE);
    if (q == MAP_FAILED || q == old) return 4;
    if (!filled(q, PAGE, 22) || !filled(q + PAGE, PAGE, 33) || !filled(q + 2 * PAGE, PAGE, 0))
        return 5;
    /* A successful no-replace allocation proves the old pages are both free. */
    if (mmap(old, 2 * PAGE, RW, PRIVATE | MAP_FIXED_NOREPLACE, -1, 0) != old) return 6;
    if (!filled(old, 2 * PAGE, 0) || !filled(p, PAGE, 11) || !filled(right, PAGE, 44)) return 7;
    if (mremap(q, 3 * PAGE, PAGE, 0) != q) return 8;
    unsigned char bits[2] = {1, 1};
    if (mincore(q + PAGE, PAGE, bits) != -1 || errno != ENOMEM) return 9;
    if (mremap(q, PAGE, 2 * PAGE, 0) != q) return 10;
    if (!filled(q, PAGE, 22) || !filled(q + PAGE, PAGE, 0)) return 11;
    if (munmap(q, 2 * PAGE) || munmap(p, 4 * PAGE)) return 12;

    /* Move an untouched reservation. Neither page may become populated
     * or readable until the caller changes its protection. */
    p = mmap(NULL, 2 * PAGE, PROT_NONE, PRIVATE, -1, 0);
    if (p == MAP_FAILED || mprotect(p + PAGE, PAGE, RW)) return 13;
    p[PAGE] = 55;
    q = mremap(p, PAGE, 2 * PAGE, MREMAP_MAYMOVE);
    if (q == MAP_FAILED || q == p || p[PAGE] != 55) return 14;
    if (mincore(q, 2 * PAGE, bits) || (bits[0] & 1) || (bits[1] & 1)) return 15;
    for (int i = 0; i < 2; ++i)
        if (madvise(q + i * PAGE, PAGE, MADV_POPULATE_READ) != -1 || errno != EINVAL) return 16;
    if (mprotect(q, 2 * PAGE, RW) || !filled(q, 2 * PAGE, 0)) return 17;
    if (munmap(q, 2 * PAGE) || munmap(p + PAGE, PAGE)) return 18;
    static const char ok[] = "mremap ENOMEM intact, moved, neighbours intact, shrunk, grown, sparse PROT_NONE\n";
    return write(STDOUT_FILENO, ok, sizeof ok - 1) == (ssize_t)sizeof ok - 1 ? 0 : 19;
}
