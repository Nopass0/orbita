/* Orbita x86-64, data only. Never jump into any mapping. The kernel's
 * uname copy is the writer, so an RX denial can be tested without a fault. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

enum { PAGE = 4096, RW = PROT_READ | PROT_WRITE, RX = PROT_READ | PROT_EXEC };

static int failed_copy(void *p) {
    errno = 0;
    return syscall(SYS_uname, p) == -1 && errno == EFAULT;
}

static int private_pages(void) {
    unsigned char *p = mmap(NULL, PAGE * 2, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (p == MAP_FAILED || !failed_copy(p) || mprotect(p, 2 * PAGE, RW)) return 10;
    memset(p, 'A', 2 * PAGE);
    if (mprotect(p, 1, RX) || !failed_copy(p) || p[0] != 'A' || p[PAGE - 1] != 'A') return 11;
    if (syscall(SYS_uname, p + PAGE) || p[PAGE] == 'A') return 12;
    // The rejected range spans two VMAs. Neither may acquire new rights.
    if (mprotect(p, 2 * PAGE, RW | PROT_EXEC) != -1 || errno != EACCES) return 13;
    if (mprotect(p, PAGE, PROT_WRITE | PROT_EXEC) != -1 || errno != EACCES) return 14;
    if (!failed_copy(p) || p[0] != 'A' || syscall(SYS_uname, p + PAGE)) return 15;
    if (mprotect(p, PAGE, RW) || syscall(SYS_uname, p) || p[0] == 'A') return 16;
    return munmap(p, 2 * PAGE) ? 17 : 0;
}

static int shared_data(void) {
    int fd = memfd_create("data", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    if (fd < 0 || ftruncate(fd, PAGE)) return 20;
    int copy = dup(fd);
    if (copy < 0) return 21;
    unsigned char *rw = mmap(NULL, PAGE, RW, MAP_SHARED, fd, 0);
    unsigned char *ro = mmap(NULL, PAGE, PROT_READ, MAP_SHARED, copy, 0);
    if (rw == MAP_FAILED || ro == MAP_FAILED) return 22;
    rw[0] = 'L';
    if (ro[0] != 'L' || !failed_copy(ro)) return 23;
    if (mmap(NULL, PAGE, RX, MAP_SHARED, copy, 0) != MAP_FAILED || errno != EPERM) return 24;
    if (mprotect(ro, PAGE, RX) != -1 || errno != EACCES) return 25;
    if (fcntl(copy, F_ADD_SEALS, F_SEAL_WRITE) != -1 || errno != EBUSY) return 26;
    if (munmap(rw, PAGE) || munmap(ro, PAGE)) return 27;
    if (fcntl(fd, F_ADD_SEALS, F_SEAL_WRITE | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_SEAL)) return 28;
    if (pwrite(copy, "T", 1, 0) != -1 || errno != EPERM) return 29;
    if (mmap(NULL, PAGE, RX, MAP_SHARED, fd, 0) != MAP_FAILED || errno != EPERM) return 30;
    ro = mmap(NULL, PAGE, PROT_READ, MAP_SHARED, copy, 0);
    if (ro == MAP_FAILED || ro[0] != 'L' || !failed_copy(ro)) return 31;
    if (mprotect(ro, PAGE, RX) != -1 || errno != EACCES) return 32;
    return munmap(ro, PAGE) || close(copy) || close(fd) ? 33 : 0;
}

int main(void) {
    int error = private_pages();
    if (!error) error = shared_data();
    if (error) return error;
    const char ok[] = "NONE RW RX RW, RX write EFAULT, WX RWX EACCES, memfd seal and noexec verified\n";
    return write(STDOUT_FILENO, ok, sizeof(ok) - 1) == sizeof(ok) - 1 ? 0 : 40;
}
