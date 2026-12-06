/* Private typed parser body. The includer supplies INPUT (API character),
 * READ (non-lossy scanner element) and PARSE (internal function name).
 * This file intentionally has no include guard. */
static ParsedInteger ORB_INTEGER_PARSE(const ORB_INTEGER_INPUT *input,
                                      ORB_INTEGER_INPUT **end, int base,
                                      Magnitude positive_limit, Magnitude negative_limit) {
    ParsedInteger result = {0, 0, 0};
    const ORB_INTEGER_READ *p = (const ORB_INTEGER_READ *)input;
    if (end) *end = (ORB_INTEGER_INPUT *)input;
    if (base != 0 && (base < 2 || base > 36)) {
        errno = EINVAL;
        return result;
    }
    while (*p == ' ' || (*p >= '\t' && *p <= '\r')) ++p;
    if (*p == '+' || *p == '-') {
        result.negative = *p == '-';
        ++p;
    }
    /* A prefix is consumed only when a hex digit follows. In "0x?",
     * the leading zero still counts as a valid digit. */
    if ((base == 0 || base == 16) && *p == '0' && (p[1] == 'x' || p[1] == 'X') &&
        digit((Magnitude)p[2]) < 16u) {
        base = 16;
        p += 2;
    } else if (base == 0) {
        base = *p == '0' ? 8 : 10;
    }
    const ORB_INTEGER_READ *first = p;
    const Magnitude limit = result.negative ? negative_limit : positive_limit;
    const Magnitude cutoff = limit / (unsigned)base;
    const Magnitude tail = limit % (unsigned)base;
    unsigned next;
    while ((next = digit((Magnitude)*p)) < (unsigned)base) {
        if (result.value > cutoff || (result.value == cutoff && next > tail)) {
            result.overflow = 1;
        } else if (!result.overflow) {
            result.value = result.value * (unsigned)base + next;
        }
        ++p;
    }
    if (end && p != first) *end = (ORB_INTEGER_INPUT *)p;
    if (result.overflow) errno = ERANGE;
    return result;
}
