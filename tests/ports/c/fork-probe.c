/* Preemptive fork + waitpid + interprocess pipe probe (stage 2b).
 *
 * Child 1 inherits the pipe, writes "fork-child" and exits 7. The parent
 * blocks on read (empty pipe) so the scheduler switches to the child, then
 * blocks in waitpid for child 2 (which exits 9 without writing), exercising
 * both blocking paths and two address-space switches. */
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

/* Force separate data pages for user and kernel writes. */
static volatile unsigned char pages[3][4096] __attribute__((aligned(4096)));

static int cow_probe(void)
{
    int channel[2], status = 0;
    if (pipe(channel)) return 202;
    pages[0][17] = 31;
    pages[1][0] = 32;
    pages[2][0] = 33;
    const pid_t child = fork();
    if (child < 0) return 203;
    if (!child) {
        if (pages[0][17] != 31 || pages[1][0] != 32) _exit(204);
        pages[0][17] = 41;
        const pid_t grandchild = fork();
        if (grandchild < 0) _exit(205);
        if (!grandchild) {
            if (pages[0][17] != 41 || pages[2][0] != 33) _exit(206);
            pages[0][17] = 51;
            pages[2][0] = 53;
            _exit(12);
        }
        if (waitpid(grandchild, &status, 0) != grandchild ||
            !WIFEXITED(status) || WEXITSTATUS(status) != 12 ||
            pages[0][17] != 41 || pages[2][0] != 33) _exit(207);
        if (write(channel[1], "K", 1) != 1) _exit(208);
        _exit(13);
    }
    pages[0][17] = 61;
    if (read(channel[0], (void *)pages[1], 1) != 1 || pages[1][0] != 'K')
        return 209;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status) ||
        WEXITSTATUS(status) != 13 || pages[0][17] != 61 || pages[2][0] != 33)
        return 210;
    pages[2][0] = 63; /* sole remaining owner */
    close(channel[0]);
    close(channel[1]);
    printf("fork-probe: COW three generations ok\n");
    return 0;
}

int orb_app_main(void)
{
    int fds[2];
    if (pipe(fds) != 0) return 190;

    const pid_t first = fork();
    if (first < 0) return 191;
    if (first == 0) {
        const char message[] = "fork-child";
        if (write(fds[1], message, sizeof message - 1) != (ssize_t)(sizeof message - 1))
            _exit(21);
        _exit(7);
    }

    char buffer[32];
    memset(buffer, 0, sizeof buffer);
    const ssize_t count = read(fds[0], buffer, sizeof buffer);
    if (count != 10 || memcmp(buffer, "fork-child", 10) != 0) return 192;

    int status = 0;
    if (waitpid(first, &status, 0) != first) return 193;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 7) return 194;

    const pid_t second = fork();
    if (second < 0) return 195;
    if (second == 0) _exit(9);
    status = 0;
    if (waitpid(second, &status, 0) != second) return 196;
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 9) return 197;

    /* WNOHANG never schedules a child. The two busy loops also exercise
     * distinct XMM and GPR values across timer-driven round trips. */
    const pid_t third = fork();
    if (third < 0) return 198;
    const unsigned long token = third ? 0x12345678UL : 0x76543210UL;
    for (int round = 0; round < 32; ++round) {
        unsigned long observed;
        __asm__ volatile (
            "movq %1, %%xmm3\n\t"
            "mov $4000000, %%ecx\n"
            "1: sub $1, %%ecx\n\t"
            "jnz 1b\n\t"
            "movq %%xmm3, %0"
            : "=r"(observed) : "r"(token) : "rcx", "xmm3", "cc");
        if (observed != token) _exit(199);
        if (!third) {
            if (round == 3) _exit(11);
            continue;
        }
        const pid_t done = waitpid(third, &status, WNOHANG);
        if (done == 0) continue;
        if (done != third || !WIFEXITED(status) || WEXITSTATUS(status) != 11)
            return 200;
        printf("fork-probe: timer child=%d status=11 round=%d\n", (int)third, round);
        break;
    }
    if (WEXITSTATUS(status) != 11) return 201;

    int cow = cow_probe();
    if (cow) return cow;
    printf("fork-probe: first=%d status=%d second=%d status=%d data=%s\n",
           (int)first, 7, (int)second, 9, buffer);
    return 0;
}
