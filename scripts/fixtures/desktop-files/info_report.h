/* Each application writes the allocation in bytes and the change instant
 * in FILETIME ticks from its own native handle. Compare all 64 bits. */
#define INFO_FIELDS "0000000000000000 0000000000000000\n"

static void info_report(char *out, unsigned long long bytes, unsigned long long ticks) {
    static const char hex[] = "0123456789abcdef";
    for (int i = 15; i >= 0; --i) {
        out[i] = hex[bytes & 15];
        out[17+i] = hex[ticks & 15];
        bytes >>= 4;
        ticks >>= 4;
    }
}
