/* Independent Linux x86-64 reader for winresult. No path here is writable.
 * Check the timestamps before reading any bytes of the Windows file. */
#include "linux_call.h"
#include "info_report.h"
#ifdef STACK_PROBE
#include "stack_probe.h"
#endif

static int check(void) {
    static const char prefix[] = "windows:linux:";
    static char message[] = INFO_FIELDS
#ifdef WIN_TREE_PROBE
        "linux verified tree receipt and cleanup\n"
#endif
#ifdef WIN_PATH_PROBE
        "linux verified UTF-8 file\n"
#endif
        "linux verified Win64 dates and size\n";
    unsigned char seed[17], data[31];
    long st[18];
#ifdef STACK_PROBE
    if (!probe(stack_group())) return 31;
#endif
    long fd = invoke(2, (long)"deskseed", 0, 0);
    if (fd < 0 || invoke(0, fd, (long)seed, sizeof(seed)) != 16 ||
        invoke(3, fd, 0, 0)) return 101;
    fd = invoke(2, (long)"winresult", 0, 0);
    if (fd < 0 || invoke(5, fd, (long)st, 0)) return 102;
    if (st[0] != 2 || st[2] != 1 || st[6] != 30 || st[7] <= 0 ||
        st[8] <= 0 || st[8] * 512UL != (unsigned long)st[7]) return 103;
    if (st[9] != -1 || st[10] != 999990000 - 100 * seed[0] ||
        st[11] != 1720001234 || st[12] != 123450000 + 100 * seed[15]) return 104;
    if (st[14] < 0 || st[14] >= 1000000000) return 105;
    if (invoke(0, fd, (long)data, sizeof(data)) != 30 ||
        invoke(3, fd, 0, 0)) return 106;
    for (int i = 0; i < 14; ++i)
        if (data[i] != prefix[i]) return 107;
    for (int i = 0; i < 16; ++i)
        if (data[14+i] != seed[i]) return 108;
#ifdef WIN_TREE_PROBE
    /* stat must report ENOENT. Interrupted I/O or permission errors fail. */
    long gone[18];
    if (invoke(4, (long)"prior", (long)gone, 0) != -2 ||
        invoke(4, (long)"tree/stage", (long)gone, 0) != -2) return 43;
    fd = invoke(2, (long)"/home/user/tree/kept/receipt", 0, 0);
    if (fd < 0 || invoke(0, fd, (long)data, sizeof(data)) != 16 ||
        invoke(3, fd, 0, 0)) return 44;
    for (int i = 0; i < 16; ++i)
        if (data[i] != seed[15-i]) return 45;
#endif
#ifdef WIN_PATH_PROBE
    fd = invoke(2, (long)"/home/user/тест/файл.txt", 0, 0);
    if (fd < 0 || invoke(0, fd, (long)data, sizeof(data)) != 16 ||
        invoke(3, fd, 0, 0)) return 46;
    for (int i = 0; i < 16; ++i)
        if (data[i] != seed[i]) return 47;
#endif
    info_report(message, st[8] * 512UL,
                116444736000000000ULL + st[13] * 10000000ULL + st[14] / 100);
    return invoke(1, 1, (long)message, sizeof(message)-1) == sizeof(message)-1 ? 0 : 109;
}

void _start(void) {
    invoke(60, check(), 0, 0);
    __builtin_unreachable();
}
